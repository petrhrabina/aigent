//! The proxy of one folder: its threads, the requests to it and what it says by itself.
//!
//! ```text
//! a call ── request ──▶ the thread of the proxy ── answer ──▶ the call, which waits for it
//!                                │
//!                                └── notification ──▶ the reader ──▶ the state of git, an event
//! ```

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::{io, thread};

use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded, select};
use domain::EventSender;
use proxy::dispatch::Dispatcher;
use rpc::{
    RequestId, RpcError,
    core::CoreRpcHandler,
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler,
    },
    source_control::DiffInfo,
};

use crate::notifications::{KnownGit, Reader};
use crate::terminal_output::Terminals;

/// Why the proxy gave no answer that could be used.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NoAnswer {
    /// Its thread has panicked, which is in the journal, or was told to end.
    #[error("the proxy of the folder has ended")]
    Ended,
    #[error("the proxy of the folder has not answered in {0:?}")]
    Late(Duration),
    #[error("{}", .0.message)]
    Refused(RpcError),
    #[error("the proxy of the folder gave an answer to another question")]
    Unexpected,
}

/// No hook runs for longer.
const DAY: Duration = Duration::from_hours(24);

/// Closed when the thread that holds the other end has ended, whatever the way.
pub(crate) type Ended = Receiver<Infallible>;

/// A running proxy. It ends when this is dropped.
pub(crate) struct Handle {
    cwd: PathBuf,
    rpc: ProxyRpcHandler,
    ended: Ended,
    git: KnownGit,
    /// Closed once the state of git is known.
    git_told: Ended,
    terminals: Terminals,
    /// How long an answer may take. A longer one is an error and not a hang.
    limit: Duration,
    /// Copied to whoever needs the proxy to run.
    uses: Use,
}

/// Held by an open document or a terminal, whose proxy must not end as an idle one.
pub(crate) type Use = Arc<()>;

/// The way to a proxy. It does not keep it running.
#[derive(Clone)]
pub(crate) struct Line {
    rpc: ProxyRpcHandler,
    ended: Ended,
    limit: Duration,
}

impl Line {
    /// Whether nobody would take a message. One sent right before the end is lost all the same.
    pub fn has_ended(&self) -> bool {
        is_closed(&self.ended)
    }

    /// The queue of the proxy takes the messages in the order they come and has no limit, so this
    /// does not wait, however far behind the proxy is.
    pub fn tell(&self, message: ProxyNotification) {
        self.rpc.notification(message);
    }

    /// Puts a question into the same queue.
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
}

impl Line {
    /// The same for who does not wait on a thread. `answered` is dropped when the proxy ends. The
    /// number is that of the request, see [`ProxyNotification::LspCancel`].
    pub(crate) fn ask_with(
        &self,
        request: ProxyRequest,
        answered: impl FnOnce(Result<ProxyResponse, RpcError>) + Send + 'static,
    ) -> RequestId {
        self.rpc.request_async(request, answered)
    }
}

/// A question whose answer is on its way.
pub(crate) struct Asked {
    answer: Receiver<Result<ProxyResponse, RpcError>>,
    ended: Ended,
    limit: Duration,
}

impl Asked {
    pub fn wait(self) -> Result<ProxyResponse, NoAnswer> {
        let Self {
            answer,
            ended,
            limit,
        } = self;
        let result = select! {
            recv(answer) -> result => result.map_err(|_| NoAnswer::Ended)?,
            // It can have answered and then ended.
            recv(ended) -> _ => answer.try_recv().map_err(|_| NoAnswer::Ended)?,
            default(limit) => return Err(NoAnswer::Late(limit)),
        };
        result.map_err(NoAnswer::Refused)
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

impl Handle {
    /// Starts the proxy of the folder `cwd`, with the watch of its files.
    pub fn start(
        cwd: &Path,
        events: EventSender,
        limit: Duration,
    ) -> io::Result<Self> {
        let rpc = ProxyRpcHandler::new();
        // The first in the queue, or a request would find a proxy without a folder.
        rpc.initialize(
            Some(cwd.to_path_buf()),
            Vec::new(),
            Vec::new(),
            std::collections::HashMap::new(),
            1,
            1,
        );
        let of_proxy = rpc.clone();
        Self::over(rpc, cwd, events, limit, |core| {
            Dispatcher::new(core, of_proxy)
        })
    }

    /// Runs what `handler` makes as the proxy.
    fn over<H: ProxyHandler>(
        rpc: ProxyRpcHandler,
        cwd: &Path,
        events: EventSender,
        limit: Duration,
        handler: impl FnOnce(CoreRpcHandler) -> H + Send + 'static,
    ) -> io::Result<Self> {
        let core = CoreRpcHandler::new();
        let (alive, ended) = bounded(0);
        let alive = Alive {
            core: core.clone(),
            _ended: alive,
        };
        let git = KnownGit::default();
        let (telling, git_told) = bounded(0);

        let terminals = Terminals::default();
        let mut reader = Reader::new(
            cwd.to_path_buf(),
            events,
            git.clone(),
            rpc.clone(),
            telling,
            terminals.clone(),
        );
        let read = core.clone();
        thread::Builder::new()
            .name(format!("events of {}", name_of(cwd)))
            .spawn(move || read.mainloop(&mut reader))?;

        let served = rpc.clone();
        // When it cannot be spawned, the drop of `alive` ends the reader.
        thread::Builder::new()
            .name(format!("proxy of {}", name_of(cwd)))
            .spawn(move || {
                let _alive = alive;
                served.mainloop(&mut handler(core));
            })?;

        Ok(Self {
            cwd: cwd.to_path_buf(),
            rpc,
            ended,
            git,
            git_told,
            terminals,
            limit,
            uses: Use::default(),
        })
    }

    pub(crate) fn a_use(&self) -> Use {
        self.uses.clone()
    }

    /// Whether a document or a terminal of it is open.
    pub(crate) fn is_used(&self) -> bool {
        Arc::strong_count(&self.uses) > 1
    }

    /// The terminals of the folder whose output is read.
    pub(crate) fn terminals(&self) -> &Terminals {
        &self.terminals
    }

    /// Asks the proxy and waits for the answer, so it is for a background thread only.
    pub fn request(&self, request: ProxyRequest) -> Result<ProxyResponse, NoAnswer> {
        self.line().ask(request).wait()
    }

    /// As `request`, for what ends when the hooks of a repository do, and those can run for minutes.
    pub(crate) fn request_long(
        &self,
        request: ProxyRequest,
    ) -> Result<ProxyResponse, NoAnswer> {
        let line = Line {
            limit: DAY,
            ..self.line()
        };
        line.ask(request).wait()
    }

    pub(crate) fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn line(&self) -> Line {
        Line {
            rpc: self.rpc.clone(),
            ended: self.ended.clone(),
            limit: self.limit,
        }
    }

    /// The last known state of git. The first time waits until the proxy has looked at it, so the
    /// folder has to be in a repository: of another one the proxy says nothing.
    pub fn git(&self) -> Result<DiffInfo, NoAnswer> {
        select! {
            recv(self.git_told) -> _ => {}
            recv(self.ended) -> _ => {}
            default(self.limit) => {}
        }
        // A state that no thread keeps up to date is not told.
        if is_closed(&self.ended) {
            return Err(NoAnswer::Ended);
        }
        let known = self.git.lock().clone();
        known.ok_or_else(|| {
            if is_closed(&self.git_told) {
                NoAnswer::Ended
            } else {
                NoAnswer::Late(self.limit)
            }
        })
    }
}

#[cfg(test)]
impl Handle {
    pub fn ended(&self) -> Ended {
        self.ended.clone()
    }

    pub fn shut_down(&self) {
        self.rpc.shutdown();
    }
}

fn is_closed(end: &Ended) -> bool {
    end.try_recv() == Err(TryRecvError::Disconnected)
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.rpc.shutdown();
    }
}

/// The last part of the path, for the name of a thread.
fn name_of(cwd: &Path) -> std::path::Display<'_> {
    cwd.file_name().map_or(cwd, Path::new).display()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A proxy that does with a request what the test says.
    struct Fake<F>(F);

    impl<F: FnMut(RequestId)> ProxyHandler for Fake<F> {
        fn handle_notification(&mut self, _: ProxyNotification) {}

        fn handle_request(&mut self, id: RequestId, _: ProxyRequest) {
            (self.0)(id);
        }
    }

    fn handle(
        limit: Duration,
        act: impl Fn(&ProxyRpcHandler, RequestId) + Send + 'static,
    ) -> Handle {
        let rpc = ProxyRpcHandler::new();
        let own = rpc.clone();
        Handle::over(
            rpc,
            Path::new("/a"),
            EventSender::default(),
            limit,
            move |_| Fake(move |id| act(&own, id)),
        )
        .unwrap()
    }

    fn ask(handle: &Handle) -> Result<ProxyResponse, NoAnswer> {
        handle.request(ProxyRequest::GetOpenFilesContent {})
    }

    /// Far more than it takes, so that a call that waited for it is seen.
    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn a_proxy_that_panicked_is_an_error_of_each_call_at_once() {
        let started = Instant::now();
        let handle = handle(LONG, |_, _| panic!("a mistake in the proxy"));
        // The first is under way when it panics, the second comes after.
        assert!(matches!(ask(&handle), Err(NoAnswer::Ended)));
        assert!(matches!(ask(&handle), Err(NoAnswer::Ended)));
        assert!(matches!(handle.git(), Err(NoAnswer::Ended)));
        assert!(started.elapsed() < LONG / 2);
    }

    #[test]
    fn a_proxy_that_does_not_answer_is_an_error_after_the_limit() {
        let limit = Duration::from_millis(30);
        let handle = handle(limit, |_, _| {});
        assert!(matches!(ask(&handle), Err(NoAnswer::Late(it)) if it == limit));
        assert!(matches!(handle.git(), Err(NoAnswer::Late(it)) if it == limit));
    }

    #[test]
    fn a_refusal_of_the_proxy_keeps_its_words() {
        let handle = handle(LONG, |rpc, id| {
            let message = "it is locked".to_string();
            rpc.handle_response(id, Err(RpcError { code: 0, message }));
        });
        let error = ask(&handle).unwrap_err();
        assert_eq!(error.to_string(), "it is locked");
    }

    #[test]
    fn both_threads_end_with_the_handle() {
        let handle = handle(LONG, |_, _| {});
        let (ended, git_told) = (handle.ended.clone(), handle.git_told.clone());
        drop(handle);
        // They are closed when the threads let go of their ends.
        for thread in [ended, git_told] {
            let closed = thread.recv_timeout(Duration::from_secs(20));
            assert_eq!(
                closed.unwrap_err(),
                crossbeam_channel::RecvTimeoutError::Disconnected
            );
        }
    }
}
