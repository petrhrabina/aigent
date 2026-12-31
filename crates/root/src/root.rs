//! The proxies of folders. One runs over each folder that is used, a main one or a worktree: it
//! has its language servers.
//!
//! ```text
//! a call ── request ──▶ the thread of the proxy ── answer ──▶ the call, which waits for it
//!                                │
//!                                └── message ──▶ the reader ──▶ each Listener
//! ```
//!
//! This crate goes away with `proxy`, once the parts of the application do the work by themselves.

#![deny(missing_docs)]

mod error;
mod messages;
mod roots;

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{io, thread};

use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded, select};
use rpc::{
    RequestId, RpcError,
    core::CoreRpcHandler,
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler,
    },
};

use crate::messages::Listeners;

pub use error::Error;
pub use messages::Listener;
pub use roots::{IDLE, Roots};

/// What a proxy does with its messages, for all folders.
pub trait Serves: Send + Sync {
    /// Handles the messages of one proxy. `core` takes what it says by itself, `rpc` the answers.
    fn handler(
        &self,
        core: CoreRpcHandler,
        rpc: ProxyRpcHandler,
    ) -> Box<dyn ProxyHandler>;

    /// Waits until the programs of all proxies have ended, but not for longer than `limit`. Returns
    /// whether they have. The proxies were told to end.
    fn wait_for_end(&self, limit: Duration) -> bool;
}

/// Closed when the thread that holds the other end has ended, whatever the way.
type Ended = Receiver<Infallible>;

/// A running proxy of one folder. It ends when this is dropped.
pub struct Root {
    cwd: PathBuf,
    line: Line,
    /// Copied to whoever needs the proxy to run.
    uses: Use,
}

/// Held by an open document, whose proxy must not end as an idle one.
pub type Use = Arc<()>;

/// The way to a proxy. It does not keep it running.
#[derive(Clone)]
pub struct Line {
    rpc: ProxyRpcHandler,
    ended: Ended,
    /// Set as soon as it is told to end, before its thread has.
    is_told_to_end: Arc<AtomicBool>,
    /// How long an answer may take. A longer one is an error and not a hang.
    limit: Duration,
}

impl Line {
    /// Whether both lead to the same run of a proxy. A folder can have another one later.
    #[cfg(test)]
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.ended.same_channel(&other.ended)
    }

    /// Whether nobody would take a message. One sent right before the end is lost all the same.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.is_told_to_end.load(Ordering::Acquire) || is_closed(&self.ended)
    }

    /// The queue of the proxy takes the messages in the order they come and has no limit, so this
    /// does not wait, however far behind the proxy is.
    pub fn tell(&self, message: ProxyNotification) {
        self.rpc.notification(message);
    }

    /// Puts a question into the same queue.
    #[must_use]
    pub fn ask(&self, request: ProxyRequest) -> Asked {
        let (sender, answer) = bounded(1);
        self.ask_with(request, move |result| {
            if sender.send(result).is_err() {
                tracing::debug!("an answer of the proxy came too late");
            }
        });
        Asked {
            answer,
            ended: self.ended.clone(),
            limit: self.limit,
        }
    }

    /// The same for who does not wait on a thread. `answered` is dropped when the proxy ends. The
    /// number is that of the request, see [`ProxyNotification::LspCancel`].
    pub fn ask_with(
        &self,
        request: ProxyRequest,
        answered: impl FnOnce(Result<ProxyResponse, RpcError>) + Send + 'static,
    ) -> RequestId {
        self.rpc.request_async(request, answered)
    }
}

/// A question whose answer is on its way.
pub struct Asked {
    answer: Receiver<Result<ProxyResponse, RpcError>>,
    ended: Ended,
    limit: Duration,
}

impl Asked {
    /// The answer, which belongs to a background thread.
    ///
    /// # Errors
    ///
    /// [`Error::Ended`], [`Error::Late`], or [`Error::Refused`] with what the proxy says.
    pub fn wait(self) -> Result<ProxyResponse, Error> {
        let Self {
            answer,
            ended,
            limit,
        } = self;
        let result = select! {
            recv(answer) -> result => result.map_err(|_| Error::Ended)?,
            // It can have answered and then ended.
            recv(ended) -> _ => answer.try_recv().map_err(|_| Error::Ended)?,
            default(limit) => return Err(Error::Late(limit)),
        };
        result.map_err(Error::Refused)
    }
}

/// Held by the thread of the proxy. Its drop, after a panic too, tells the others.
struct Alive {
    core: CoreRpcHandler,
    _ended: Sender<Infallible>,
}

impl Drop for Alive {
    fn drop(&mut self) {
        // The reader has nothing more to read.
        self.core.shutdown();
    }
}

impl Root {
    /// Starts the proxy of the folder `cwd`, with the watch of its files.
    pub(crate) fn start(
        cwd: &Path,
        limit: Duration,
        serves: Arc<dyn Serves>,
        listeners: impl FnOnce(&Line) -> Listeners,
    ) -> io::Result<Self> {
        let rpc = ProxyRpcHandler::new();
        // The first in the queue, or a request would find a proxy without a folder.
        rpc.initialize(Some(cwd.to_path_buf()), 1, 1);
        let of_proxy = rpc.clone();
        Self::over(rpc, cwd, limit, listeners, move |core| {
            serves.handler(core, of_proxy)
        })
    }

    /// Runs what `handler` makes as the proxy.
    fn over<H: ProxyHandler>(
        rpc: ProxyRpcHandler,
        cwd: &Path,
        limit: Duration,
        listeners: impl FnOnce(&Line) -> Listeners,
        handler: impl FnOnce(CoreRpcHandler) -> H + Send + 'static,
    ) -> io::Result<Self> {
        let core = CoreRpcHandler::new();
        let (alive, ended) = bounded(0);
        let alive = Alive {
            core: core.clone(),
            _ended: alive,
        };
        let served = rpc.clone();
        let line = Line {
            rpc,
            ended,
            is_told_to_end: Arc::default(),
            limit,
        };

        let mut listeners = listeners(&line);
        let read = core.clone();
        thread::Builder::new()
            .name(format!("events of {}", name_of(cwd)))
            .spawn(move || read.mainloop(&mut listeners))?;

        // When it cannot be spawned, the drop of `alive` ends the reader.
        thread::Builder::new()
            .name(format!("proxy of {}", name_of(cwd)))
            .spawn(move || {
                let _alive = alive;
                served.mainloop(&mut handler(core));
            })?;

        Ok(Self {
            cwd: cwd.to_path_buf(),
            line,
            uses: Use::default(),
        })
    }

    /// Keeps the proxy from an end as an idle one until it is dropped.
    #[must_use]
    pub fn a_use(&self) -> Use {
        self.uses.clone()
    }

    /// Whether a document of it is open.
    pub(crate) fn is_used(&self) -> bool {
        Arc::strong_count(&self.uses) > 1
    }

    /// The folder.
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The way to the proxy, for who keeps it longer than for one call.
    #[must_use]
    pub fn line(&self) -> Line {
        self.line.clone()
    }

    /// Asks the proxy and waits for the answer, so it is for a background thread only.
    ///
    /// # Errors
    ///
    /// Those of [`Asked::wait`].
    pub fn request(&self, request: ProxyRequest) -> Result<ProxyResponse, Error> {
        self.line.ask(request).wait()
    }
}

#[cfg(test)]
impl Line {
    /// As if the proxy had panicked.
    pub(crate) fn shut_down(&self) {
        self.rpc.shutdown();
    }
}

fn is_closed(end: &Ended) -> bool {
    end.try_recv() == Err(TryRecvError::Disconnected)
}

impl Drop for Root {
    fn drop(&mut self) {
        self.line.is_told_to_end.store(true, Ordering::Release);
        self.line.rpc.shutdown();
    }
}

/// The last part of the path, for the name of a thread.
fn name_of(cwd: &Path) -> std::path::Display<'_> {
    cwd.file_name().map_or(cwd, Path::new).display()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rpc::core::CoreNotification;

    use super::*;

    /// A proxy that does with a request what the test says.
    struct Fake<F>(F);

    impl<F: FnMut(RequestId)> ProxyHandler for Fake<F> {
        fn handle_notification(&mut self, _: ProxyNotification) {}

        fn handle_request(&mut self, id: RequestId, _: ProxyRequest) {
            (self.0)(id);
        }
    }

    /// Heard nothing yet. Closed when the proxy lets go of it.
    struct Ear(
        #[expect(dead_code, reason = "its drop is what is seen")] Sender<Infallible>,
    );

    impl Listener for Ear {
        fn hear(&mut self, _: &CoreNotification) {}
    }

    fn root(
        limit: Duration,
        act: impl Fn(&ProxyRpcHandler, RequestId) + Send + 'static,
    ) -> (Root, Ended) {
        let rpc = ProxyRpcHandler::new();
        let own = rpc.clone();
        let (ear, heard) = bounded(0);
        let root = Root::over(
            rpc,
            Path::new("/a"),
            limit,
            |_| Listeners(vec![Box::new(Ear(ear))]),
            move |_| Fake(move |id| act(&own, id)),
        );
        (root.unwrap(), heard)
    }

    fn ask(root: &Root) -> Result<ProxyResponse, Error> {
        let path = "/a/b.rs".into();
        root.request(ProxyRequest::GetAbilities { path })
    }

    /// Far more than it takes, so that a call that waited for it is seen.
    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn a_proxy_that_panicked_is_an_error_of_each_call_at_once() {
        let started = Instant::now();
        let (root, _) = root(LONG, |_, _| panic!("a mistake in the proxy"));
        // The first is under way when it panics, the second comes after.
        assert!(matches!(ask(&root), Err(Error::Ended)));
        assert!(matches!(ask(&root), Err(Error::Ended)));
        assert!(root.line().has_ended());
        assert!(started.elapsed() < LONG / 2);
    }

    #[test]
    fn a_proxy_that_does_not_answer_is_an_error_after_the_limit() {
        let limit = Duration::from_millis(30);
        let (root, _) = root(limit, |_, _| {});
        assert!(matches!(ask(&root), Err(Error::Late(it)) if it == limit));
    }

    #[test]
    fn a_refusal_of_the_proxy_keeps_its_words() {
        let (root, _) = root(LONG, |rpc, id| {
            let message = "it is locked".to_string();
            rpc.handle_response(id, Err(RpcError { code: 0, message }));
        });
        let error = ask(&root).unwrap_err();
        assert_eq!(error.to_string(), "it is locked");
    }

    #[test]
    fn both_threads_end_with_the_root_and_the_listeners_with_them() {
        let (root, heard) = root(LONG, |_, _| {});
        let line = root.line();
        assert!(!line.has_ended());
        drop(root);
        // Who writes to it right after that knows it at once.
        assert!(line.has_ended());
        let ended = line.ended;
        // They are closed when the threads let go of their ends.
        for thread in [ended, heard] {
            let closed = thread.recv_timeout(Duration::from_secs(20));
            assert_eq!(
                closed.unwrap_err(),
                crossbeam_channel::RecvTimeoutError::Disconnected
            );
        }
    }
}
