//! What the language servers of each folder say, as the news for the window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use lsp_types::{
    NumberOrString, ProgressParams, ProgressParamsValue, PublishDiagnosticsParams,
    WorkspaceEdit,
};

use crate::{
    FileDiagnostics, Host, News, ServedFolders, ServerWork, ids::PluginId,
    listeners::Listener, requests::ServersRpc, said::Said, told,
};

/// The servers that the plugins give to each folder.
pub struct LocalHost {
    folders: ServedFolders,
    news: Sender<News>,
}

impl LocalHost {
    /// Hears what the servers of each folder say.
    #[must_use]
    pub fn new(folders: ServedFolders) -> Self {
        let news = Sender::default();
        let telling = news.clone();
        folders.listen(move |cwd, servers| Reader {
            cwd: cwd.to_path_buf(),
            news: telling.clone(),
            servers: servers.clone(),
            works: HashMap::new(),
            marked: HashSet::new(),
        });
        Self { folders, news }
    }
}

impl Host for LocalHost {
    fn news(&self) -> UnboundedReceiver<News> {
        self.news.subscribe()
    }

    fn restart(&self, cwd: &Path) {
        // Where none runs there is nothing to end, and the next open document starts them.
        if let Some(servers) = self.folders.running(cwd)
            && let Err(error) = servers.restart_servers()
        {
            tracing::debug!("{error:#}");
        }
    }

    fn answer_edit(&self, cwd: &Path, id: u64, failure: Option<String>) {
        if let Some(servers) = self.folders.running(cwd) {
            servers.edit_applied(id, failure.as_deref());
        }
    }
}

/// Turns what the servers of one folder say into news.
struct Reader {
    cwd: PathBuf,
    news: Sender<News>,
    /// For the answers to what they ask.
    servers: ServersRpc,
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
                let failure = "it is not only in files";
                self.servers.edit_applied(id, Some(failure));
            }
        }
    }
}

impl Listener for Reader {
    fn hear(&mut self, said: &Said) {
        let cwd = || self.cwd.clone();
        match said {
            Said::DiagnosticsPublished {
                server,
                diagnostics,
            } => self.on_diagnostics(*server, diagnostics.clone()),
            Said::WorkProgressed { server, progress } => {
                self.on_progress(*server, progress.clone());
            }
            Said::EditAsked { id, edit } => {
                self.on_edit(*id, edit.clone());
            }
            Said::ServersChanged => {
                self.news.send(&News::Changed { cwd: cwd() });
            }
            Said::ServersKnowMore => {
                self.news.send(&News::KnowMore { cwd: cwd() });
            }
            Said::ServerFailed { name, why } => {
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
