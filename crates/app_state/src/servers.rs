//! What the window decides about the language servers: over which folder they are seen, who of the documents
//! hears of what, and where a problem leads.

use gpui_kit::{App, Context, Entity};
use lsp::{CodeProblem, CodeProblems, Event, ServerWork, Servers};
use serde_json::{Value, json};

use crate::data::{EditorTab, Reveal, TabKind};
use crate::{AppState, NoticeLevel};

impl AppState {
    /// Draws what they say, and gives the documents what is theirs.
    pub(crate) fn follow_servers(servers: &Entity<Servers>, cx: &mut Context<Self>) {
        cx.observe(servers, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(servers, |this, _, event, cx| match event {
            Event::Diagnostics(told) => {
                let document = this.document(told.cwd.clone(), told.path.clone());
                if let Some(document) = document {
                    document.update(cx, |it, cx| it.take_diagnostics(told, cx));
                }
            }
            Event::Changed(cwd) => {
                for document in this.documents_in(cwd) {
                    document.update(cx, document::Document::look_for_servers);
                }
            }
            Event::KnowMore(cwd) => {
                for document in this.documents_in(cwd) {
                    document.update(cx, document::Document::servers_know_more);
                }
            }
            Event::Failed { name, why } => {
                let title = format!("{name}: a language server does not run");
                let message = format!(
                    "{why}. The command Restart Language Servers starts it again."
                );
                Self::show(NoticeLevel::Warning, &title, message, cx);
            }
            Event::EditAsked { cwd, id, edit } => {
                this.on_edit_asked(cwd.clone(), *id, edit.clone(), cx);
            }
        })
        .detach();
    }

    /// `None` when the window has no language servers.
    #[must_use]
    pub fn servers(&self) -> Option<&Entity<Servers>> {
        self.servers.as_ref()
    }

    /// Whether there is a folder whose code they can look at.
    #[must_use]
    pub fn offers_servers(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.servers.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// The errors and warnings in the code of the folder that the tools work over. The problems of the
    /// application itself are in `diagnostics()`.
    #[must_use]
    pub fn code_problems<'a>(&self, cx: &'a App) -> Option<&'a CodeProblems> {
        self.servers.as_ref().map(|it| it.read(cx).problems())
    }

    /// What the servers of that folder are at, the one that says the most first.
    #[must_use]
    pub fn server_works<'a>(&self, cx: &'a App) -> &'a [ServerWork] {
        let servers = self.servers.as_ref();
        servers.map_or(&[], |it| it.read(cx).works())
    }

    /// Is called after each change of the state: the tools can work over another folder.
    pub(crate) fn look_at_servers(&mut self, cx: &mut Context<Self>) {
        let cwd = self.data.cwd();
        if let Some(servers) = &self.servers {
            servers.update(cx, |it, cx| it.show(cwd, cx));
        }
    }

    /// For the journal of problems.
    pub(crate) fn servers_snapshot(&self, cx: &App) -> Value {
        let problems = self.code_problems(cx);
        problems.map_or(Value::Null, |it| json!([it.errors, it.warnings]))
    }

    /// Goes to the place of a problem. The arrow back returns.
    pub fn open_problem(
        &mut self,
        path: &str,
        problem: &CodeProblem,
        cx: &mut Context<Self>,
    ) {
        let Some(cwd) = self.data.cwd() else { return };
        let line = problem.range.start.line + 1;
        self.note("open problem", format!("{path}:{line}"));
        // The text can have moved since the server has said it.
        let document = self.document(cwd.clone(), path.to_string());
        let now = document.and_then(|it| it.read(cx).place_of(problem));
        let tab = EditorTab {
            cwd,
            path: path.to_string(),
            kind: TabKind::File,
        };
        let at = now.unwrap_or(problem.range.start);
        self.jump(tab, Reveal::Server(at), cx);
    }

    /// Starts the language servers of the open file, or of the folder that is worked over, again.
    pub fn restart_servers(&mut self, cx: &mut Context<Self>) {
        let tab = self.data.active_tab().map(|it| it.cwd.clone());
        let Some(cwd) = tab.or_else(|| self.data.cwd()) else {
            return;
        };
        let Some(servers) = &self.servers else {
            return;
        };
        self.note("restart language servers", cwd.display());
        servers.read(cx).restart(&cwd);
        let title = "The language servers start again";
        let message = "Until they have read the project, they know less.";
        Self::show(NoticeLevel::Success, title, message.into(), cx);
    }
}
