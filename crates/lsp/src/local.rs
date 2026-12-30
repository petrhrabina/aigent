//! The language servers that the proxy of each folder runs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use lsp_types::{
    NumberOrString, ProgressParams, ProgressParamsValue, PublishDiagnosticsParams,
    WorkspaceEdit,
};
use root::{Line, Listener, Roots};
use rpc::core::CoreNotification;
use rpc::plugin::PluginId;
use rpc::proxy::ProxyNotification;

use crate::{FileDiagnostics, Host, News, ServerWork, told};

/// The servers of the plugins, in the proxy of each folder.
pub struct LocalHost {
    roots: Roots,
    news: Sender<News>,
}

impl LocalHost {
    /// Hears what the servers of each proxy say.
    #[must_use]
    pub fn new(roots: Roots) -> Self {
        let news = Sender::default();
        let telling = news.clone();
        roots.listen(move |cwd, line| Reader {
            cwd: cwd.to_path_buf(),
            news: telling.clone(),
            line: line.clone(),
            works: HashMap::new(),
            marked: HashSet::new(),
        });
        Self { roots, news }
    }

    fn tell(&self, cwd: &Path, message: ProxyNotification) {
        // Without a proxy there is no server that would hear it.
        if let Some(root) = self.roots.running(cwd) {
            root.line().tell(message);
        }
    }
}

impl Host for LocalHost {
    fn news(&self) -> UnboundedReceiver<News> {
        self.news.subscribe()
    }

    fn restart(&self, cwd: &Path) {
        self.tell(cwd, ProxyNotification::RestartServers {});
    }

    fn answer_edit(&self, cwd: &Path, id: u64, failure: Option<String>) {
        self.tell(cwd, ProxyNotification::EditApplied { id, failure });
    }
}

/// Turns what the servers of one proxy say into news.
struct Reader {
    cwd: PathBuf,
    news: Sender<News>,
    /// For the answers to what they ask.
    line: Line,
    /// What they are at, and the files that each has said something of. It ends with them.
    works: HashMap<(u64, String), ServerWork>,
    marked: HashSet<(u64, String)>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        for (server, path) in std::mem::take(&mut self.marked) {
            self.news.send(&News::Diagnostics(FileDiagnostics {
                cwd: self.cwd.clone(),
                path,
                server,
                revision: None,
                items: Vec::new().into(),
            }));
        }
        for (id, _) in std::mem::take(&mut self.works) {
            self.tell_work(id, None);
        }
    }
}

impl Reader {
    fn tell_work(&self, id: (u64, String), work: Option<ServerWork>) {
        let cwd = self.cwd.clone();
        self.news.send(&News::Work { cwd, id, work });
    }

    fn on_diagnostics(
        &mut self,
        server: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        let diagnostics = told::diagnostics_of(&self.cwd, server, diagnostics);
        if let Some(diagnostics) = diagnostics {
            let file = (diagnostics.server, diagnostics.path.clone());
            if diagnostics.items.is_empty() {
                self.marked.remove(&file)
            } else {
                self.marked.insert(file)
            };
            self.news.send(&News::Diagnostics(diagnostics));
        }
    }

    fn on_progress(&mut self, server: PluginId, progress: ProgressParams) {
        let token = match progress.token {
            NumberOrString::Number(number) => number.to_string(),
            NumberOrString::String(text) => text,
        };
        let ProgressParamsValue::WorkDone(told) = progress.value;
        let id = (server.0, token);
        let work = told::work(self.works.get(&id), told);
        match &work {
            Some(work) => self.works.insert(id.clone(), work.clone()),
            None => self.works.remove(&id),
        };
        self.tell_work(id, work);
    }

    fn on_edit(&self, id: u64, edit: WorkspaceEdit) {
        match told::files_edit(&self.cwd, edit) {
            Ok(edit) => self.news.send(&News::EditAsked {
                cwd: self.cwd.clone(),
                id,
                edit,
            }),
            Err(error) => {
                tracing::warn!(%error, "an edit of a server is refused");
                let failure = Some("it is not only in files".to_string());
                self.line
                    .tell(ProxyNotification::EditApplied { id, failure });
            }
        }
    }
}

impl Listener for Reader {
    fn hear(&mut self, message: &CoreNotification) {
        let cwd = || self.cwd.clone();
        match message {
            CoreNotification::PublishDiagnostics {
                server,
                diagnostics,
            } => self.on_diagnostics(*server, diagnostics.clone()),
            CoreNotification::WorkDoneProgress { server, progress } => {
                self.on_progress(*server, progress.clone());
            }
            CoreNotification::ApplyEdit { id, edit } => {
                self.on_edit(*id, edit.clone());
            }
            CoreNotification::ServersChanged {} => {
                self.news.send(&News::Changed { cwd: cwd() });
            }
            CoreNotification::AskServersAgain {} => {
                self.news.send(&News::KnowMore { cwd: cwd() });
            }
            CoreNotification::ServerFailed { name, why } => {
                self.news.send(&News::Failed {
                    cwd: cwd(),
                    name: name.clone(),
                    why: why.clone(),
                });
            }
            _ => {}
        }
    }
}
