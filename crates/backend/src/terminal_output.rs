//! The output of terminals on its way from the reader of a proxy to who reads it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use domain::TerminalOutput;
use futures::channel::mpsc::UnboundedSender;
use parking_lot::Mutex;
use root::{Line, Listener};
use rpc::core::CoreNotification;
use rpc::terminal::TermId;

/// The terminals of all folders whose output has somebody to read it.
pub(crate) type Terminals = Arc<Mutex<HashMap<TermId, Running>>>;

/// Hears the terminals of one proxy.
pub(crate) struct Hears {
    pub terminals: Terminals,
    pub line: Line,
}

impl Hears {
    /// The last that a terminal says.
    fn ended(&self, id: TermId, end: TerminalOutput) {
        if let Some(terminal) = self.terminals.lock().remove(&id) {
            terminal.tell(end);
        }
    }
}

impl Listener for Hears {
    fn hear(&mut self, message: &CoreNotification) {
        match message {
            CoreNotification::UpdateTerminal { term_id, content } => {
                if let Some(terminal) = self.terminals.lock().get(term_id) {
                    terminal.tell(TerminalOutput::Bytes(content.clone()));
                }
            }
            CoreNotification::TerminalProcessId {
                term_id,
                process_id,
            } => {
                let terminals = self.terminals.lock();
                if let (Some(terminal), Some(pid)) =
                    (terminals.get(term_id), process_id)
                {
                    terminal.started(*pid);
                }
            }
            CoreNotification::TerminalProcessStopped { term_id, exit_code } => {
                self.ended(*term_id, TerminalOutput::Ended(*exit_code));
            }
            CoreNotification::TerminalLaunchFailed { term_id, error } => {
                self.ended(*term_id, TerminalOutput::Failed(error.clone()));
            }
            _ => {}
        }
    }
}

impl Drop for Hears {
    fn drop(&mut self) {
        // Nothing more comes from them, and who reads one is to know.
        let mut terminals = self.terminals.lock();
        terminals.retain(|_, it| !it.line.is_same(&self.line));
    }
}

/// What the reader of the proxy knows of a terminal.
pub(crate) struct Running {
    output: UnboundedSender<TerminalOutput>,
    shell: Arc<Shell>,
    line: Line,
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
    pub fn new(
        output: UnboundedSender<TerminalOutput>,
        shell: Arc<Shell>,
        line: Line,
    ) -> Self {
        Self {
            output,
            shell,
            line,
        }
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
