//! What the Agent panel takes from the app and leaves there: the files of the workspace, and what
//! is kept for the next start.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use agent_ui::{AgentStore, Draft, ListFiles};
use app_types::{
    session::{AgentDraft, AgentDrafts, AgentInfo},
    workspace::LapceWorkspace,
};
use common::CommonData;
use db::LapceDb;
use rpc::proxy::ProxyResponse;

/// Keeps what the user chose and wrote in the panel in the app's database.
#[derive(Debug)]
pub(crate) struct Store {
    workspace: Arc<LapceWorkspace>,
    /// What is saved; read with the first use.
    drafts: RefCell<Option<AgentDrafts>>,
}

impl Store {
    pub(crate) fn new(workspace: Arc<LapceWorkspace>) -> Self {
        Self {
            workspace,
            drafts: RefCell::new(None),
        }
    }

    fn with_drafts<T>(&self, use_them: impl FnOnce(&mut AgentDrafts) -> T) -> T {
        let mut drafts = self.drafts.borrow_mut();
        use_them(drafts.get_or_insert_with(|| {
            let drafts = LapceDb::global().agent_drafts(&self.workspace);
            db::stored("the drafts of the agent", drafts).unwrap_or_default()
        }))
    }
}

impl AgentStore for Store {
    fn profile(&self) -> Option<String> {
        let info = LapceDb::global().agent_info();
        db::stored("the state of the agent", info)?.profile
    }

    fn save_profile(&self, id: &str) {
        LapceDb::global().save_agent_info(AgentInfo {
            profile: Some(id.to_string()),
        });
    }

    fn draft(&self, thread: Option<&str>) -> Draft {
        let draft = self.with_drafts(|drafts| {
            drafts.threads.get(thread.unwrap_or_default()).cloned()
        });
        let AgentDraft { text, queue } = draft.unwrap_or_default();
        Draft { text, queue }
    }

    fn save_draft(&self, thread: Option<&str>, draft: Draft) {
        let thread = thread.unwrap_or_default();
        let changed = self.with_drafts(|drafts| {
            let is_empty = draft.is_empty();
            let Draft { text, queue } = draft;
            let new = (!is_empty).then_some(AgentDraft { text, queue });
            if drafts.threads.get(thread) == new.as_ref() {
                return None;
            }
            match new {
                Some(new) => drafts.threads.insert(thread.to_string(), new),
                None => drafts.threads.remove(thread),
            };
            Some(drafts.clone())
        });
        if let Some(drafts) = changed {
            LapceDb::global().save_agent_drafts(self.workspace.clone(), drafts);
        }
    }
}

/// Lists the files of the workspace for the completion of `@`, as the palette does.
pub(crate) fn list_files(common: &Rc<CommonData>) -> ListFiles {
    let common = common.clone();
    Rc::new(move |done| {
        let send = common.scope.create_sender(done);
        common.proxy.get_files(move |result| {
            let files = match result {
                Ok(ProxyResponse::GetFilesResponse { items }) => items,
                other => {
                    tracing::warn!("no files for the agent: {other:?}");
                    Vec::new()
                }
            };
            send(files);
        });
    })
}
