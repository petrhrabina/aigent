//! The output of terminals on its way from the reader of a proxy to who reads it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use domain::TerminalOutput;
use futures::channel::mpsc::UnboundedSender;
use parking_lot::Mutex;
use rpc::terminal::TermId;

/// The terminals of one proxy whose output has somebody to read it.
pub(crate) type Terminals = Arc<Mutex<HashMap<TermId, Running>>>;

/// What the reader of the proxy knows of a terminal.
pub(crate) struct Running {
    output: UnboundedSender<TerminalOutput>,
    shell: Arc<Shell>,
}

#[derive(Default)]
pub(crate) struct Shell {
    /// The number of its process, once it has started.
    pid: OnceLock<u32>,
    has_ended: AtomicBool,
}

impl Shell {
    pub fn has_ended(&self) -> bool {
        self.has_ended.load(Ordering::Acquire)
    }

    /// `None` after the end, the number can belong to another process then.
    pub fn pid(&self) -> Option<u32> {
        self.pid.get().copied().filter(|_| !self.has_ended())
    }
}

impl Running {
    pub fn new(output: UnboundedSender<TerminalOutput>, shell: Arc<Shell>) -> Self {
        Self { output, shell }
    }

    pub fn started(&self, pid: u32) {
        self.shell.pid.get_or_init(|| pid);
    }

    pub fn tell(&self, output: TerminalOutput) {
        if !matches!(output, TerminalOutput::Bytes(_)) {
            self.shell.has_ended.store(true, Ordering::Release);
        }
        if self.output.unbounded_send(output).is_err() {
            tracing::trace!("the output of a closed terminal is dropped");
        }
    }
}
