//! The servers of one folder that run, on two threads of its own.
//!
//! ```text
//! a question ─▶ the thread of the servers ─▶ a plugin or a server ─▶ the answer
//!                       │                        │
//!                       └────────── Said ────────┴─▶ the reader ─▶ each Listener
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{io, thread};

use process::Environment;

use crate::{
    folder::ServersOfFolder,
    listeners::Listeners,
    plugins::PluginSource,
    requests::ServersRpc,
    said::{Said, Sayer},
};

/// What runs for one folder. It ends when this is dropped.
pub(crate) struct Run {
    cwd: PathBuf,
    servers: ServersRpc,
    /// Copied to whoever needs the servers to run.
    uses: Use,
}

/// Held by an open document, whose servers must not end as idle ones.
pub(crate) type Use = Arc<()>;

/// Held by the thread of the servers. Its drop, after a panic too, tells the others.
struct Alive(ServersRpc);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.set_ended();
        // The reader has nothing more to read.
        self.0.sayer.say(Said::Ended);
    }
}

impl Run {
    /// Starts the threads of the folder `cwd`. A plugin or a server starts only with an open file.
    pub(crate) fn start(
        cwd: &Path,
        environment: Environment,
        plugins: Arc<dyn PluginSource>,
        listeners: impl FnOnce(&ServersRpc) -> Listeners,
    ) -> io::Result<Self> {
        let said = Sayer::new();
        let servers = ServersRpc::new(said.clone(), environment);
        let alive = Alive(servers.clone());

        let mut listeners = listeners(&servers);
        thread::Builder::new()
            .name(format!("events of {}", name_of(cwd)))
            .spawn(move || {
                for said in said.rx() {
                    if matches!(said, Said::Ended) {
                        return;
                    }
                    listeners.hear(&said);
                }
            })?;

        // When it cannot be spawned, the drop of `alive` ends the reader.
        let (workspace, rpc) = (cwd.to_path_buf(), servers.clone());
        thread::Builder::new()
            .name(format!("servers of {}", name_of(cwd)))
            .spawn(move || {
                let _alive = alive;
                let plugins = plugins.of_folder(Some(workspace), rpc.clone());
                ServersOfFolder::new(rpc, plugins).mainloop();
            })?;

        Ok(Self {
            cwd: cwd.to_path_buf(),
            servers,
            uses: Use::default(),
        })
    }

    /// Keeps the servers from an end as idle ones until it is dropped.
    pub(crate) fn a_use(&self) -> Use {
        self.uses.clone()
    }

    /// Whether a document of it is open.
    pub(crate) fn is_used(&self) -> bool {
        Arc::strong_count(&self.uses) > 1
    }

    pub(crate) fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The way to the servers. It does not keep them running.
    pub(crate) fn servers(&self) -> &ServersRpc {
        &self.servers
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.servers.shutdown();
    }
}

/// The last part of the path, for the name of a thread.
fn name_of(cwd: &Path) -> std::path::Display<'_> {
    cwd.file_name().map_or(cwd, Path::new).display()
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::time::Duration;

    use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
    use lsp_types::Position;

    use super::*;
    use crate::{listeners::Listener, plugins::Nobody, plugins::Plugins};

    /// Hears nothing. Closed when the servers let go of it.
    struct Ear(
        #[expect(dead_code, reason = "its drop is what is seen")] Sender<Infallible>,
    );

    impl Listener for Ear {
        fn hear(&mut self, _: &Said) {}
    }

    /// Plugins that take the thread of the servers along.
    struct Broken;

    impl PluginSource for Broken {
        fn of_folder(&self, _: Option<PathBuf>, _: ServersRpc) -> Box<dyn Plugins> {
            panic!("a mistake in the plugins")
        }
    }

    const LONG: Duration = Duration::from_secs(20);

    fn run(
        plugins: Arc<dyn PluginSource>,
    ) -> (Run, crossbeam_channel::Receiver<Infallible>) {
        let (ear, heard) = bounded(0);
        let run =
            Run::start(Path::new("/a"), Environment::inherited(), plugins, |_| {
                Listeners(vec![Box::new(Ear(ear))])
            });
        (run.unwrap(), heard)
    }

    fn assert_closed(heard: &crossbeam_channel::Receiver<Infallible>) {
        let closed = heard.recv_timeout(LONG);
        assert_eq!(closed.unwrap_err(), RecvTimeoutError::Disconnected);
    }

    /// Who asks before and after it is not left waiting.
    #[test]
    fn a_question_to_servers_that_panicked_ends_at_once() {
        let (run, heard) = run(Arc::new(Broken));
        let ask = || {
            let (sender, answer) = crossbeam_channel::unbounded::<()>();
            let path = Path::new("/a/b.rs");
            run.servers()
                .hover(path, Position::default(), move |_, _| drop(sender));
            answer.recv_timeout(LONG)
        };
        assert_eq!(ask(), Err(RecvTimeoutError::Disconnected));
        assert_closed(&heard);
        assert!(run.servers().has_ended());
        assert_eq!(ask(), Err(RecvTimeoutError::Disconnected));
    }

    #[test]
    fn both_threads_end_with_the_run_and_the_listeners_with_them() {
        let (run, heard) = run(Arc::new(Nobody));
        let servers = run.servers().clone();
        assert!(!servers.has_ended());
        drop(run);
        // Who writes to it right after that knows it at once.
        assert!(servers.has_ended());
        // It is closed when the reader ends, which the thread of the servers tells it to.
        assert_closed(&heard);
    }
}
