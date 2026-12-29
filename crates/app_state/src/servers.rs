//! What the language servers say by themselves: what is wrong in the code of the folder that is
//! worked over, what they are at, and that one has failed. They say it far more often than anybody
//! can read it, so it is gathered for a while.

use std::cmp::Reverse;
use std::path::PathBuf;
use std::time::Duration;

use domain::{FileDiagnostics, ServerWork, Severity};
use gpui_kit::{Context, Task};

use crate::code_data::{CodeProblem, CodeProblems, FileProblems};
use crate::data::{EditorTab, Reveal, TabKind};
use crate::{AppState, NoticeLevel, update};

/// How often the list of problems can be another. With each letter a server looks at the file anew.
const PROBLEMS: Duration = Duration::from_millis(300);

/// How often it is seen how far a server is.
const WORK: Duration = Duration::from_millis(100);

/// What waits for its turn to be shown.
#[derive(Default)]
pub(crate) struct FromServers {
    /// All the works that go on, in all folders, in the order they began.
    works: Vec<(PathBuf, (u64, String), ServerWork)>,
    showing_works: Option<Task<()>>,
    showing_problems: Option<Task<()>>,
}

impl AppState {
    pub(crate) fn on_diagnostics(
        &mut self,
        told: FileDiagnostics,
        cx: &mut Context<Self>,
    ) {
        let document = self.document(told.cwd.clone(), told.path.clone());
        if let Some(document) = document {
            document.update(cx, |it, cx| it.take_diagnostics(&told, cx));
        }
        let is_shown = Some(&told.cwd) == self.data.cwd().as_ref();
        let is_new = self.known_diagnostics.keep(told);
        if is_new && is_shown && self.from_servers.showing_problems.is_none() {
            self.from_servers.showing_problems = Some(cx.spawn(async |this, cx| {
                cx.background_executor().timer(PROBLEMS).await;
                update(&this, cx, |this, cx| {
                    this.from_servers.showing_problems = None;
                    this.renew_problems();
                    this.changed(cx);
                });
            }));
        }
    }

    /// The problems and the works of the folder that is worked over now.
    pub(crate) fn look_at_servers(&mut self) {
        self.renew_problems();
        self.data.server_works = self.works_now();
    }

    fn renew_problems(&mut self) {
        let mut problems = CodeProblems {
            version: self.data.code_problems.version + 1,
            ..CodeProblems::default()
        };
        let cwd = self.data.cwd().unwrap_or_default();
        for (path, lists) in self.known_diagnostics.in_folder(&cwd) {
            let mut items: Vec<_> = lists.flat_map(CodeProblem::of).collect();
            items.sort_by_key(|it| (it.severity, it.range.start));
            for item in &items {
                match item.severity {
                    Severity::Error => problems.errors += 1,
                    Severity::Warning => problems.warnings += 1,
                    Severity::Info | Severity::Hint => problems.notes += 1,
                }
            }
            let path = path.to_string();
            problems.files.push(FileProblems { path, items });
        }
        problems.files.sort_by(|a, b| {
            let worst = |it: &FileProblems| it.items.first().map(|it| it.severity);
            (worst(a), &a.path).cmp(&(worst(b), &b.path))
        });
        self.data.code_problems = problems;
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

    // The works

    pub(crate) fn on_server_work(
        &mut self,
        cwd: PathBuf,
        id: (u64, String),
        work: Option<ServerWork>,
        cx: &mut Context<Self>,
    ) {
        let is_shown = Some(&cwd) == self.data.cwd().as_ref();
        let works = &mut self.from_servers.works;
        let known = works.iter().position(|(of, it, _)| *of == cwd && *it == id);
        match (known, work) {
            (Some(known), Some(work)) => works[known].2 = work,
            (Some(known), None) => {
                works.remove(known);
            }
            (None, Some(work)) => works.push((cwd, id, work)),
            (None, None) => return,
        }
        // The first word waits too: a work that is over at once is not worth a blink.
        if is_shown && self.from_servers.showing_works.is_none() {
            self.from_servers.showing_works = Some(cx.spawn(async |this, cx| {
                cx.background_executor().timer(WORK).await;
                update(&this, cx, |this, cx| {
                    this.from_servers.showing_works = None;
                    let now = this.works_now();
                    if now != this.data.server_works {
                        this.data.server_works = now;
                        this.changed(cx);
                    }
                });
            }));
        }
    }

    /// The last one to begin is the first.
    fn works_now(&self) -> Vec<ServerWork> {
        let cwd = self.data.cwd();
        let works = self.from_servers.works.iter().rev();
        let works = works.filter(|(of, ..)| Some(of) == cwd.as_ref());
        let mut works: Vec<_> = works.map(|(.., work)| work.clone()).collect();
        // One that says how much is left says more than the others.
        works.sort_by_key(|it| Reverse(it.percent.is_some()));
        works
    }

    // The life of the servers

    pub(crate) fn on_server_failed(
        &mut self,
        name: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) {
        let title = format!("{name}: a language server does not run");
        let message =
            format!("{why}. The command Restart Language Servers starts it again.");
        self.show(NoticeLevel::Warning, &title, message, cx);
    }

    /// Starts the language servers of the open file, or of the folder that is worked over, again.
    pub fn restart_servers(&mut self, cx: &mut Context<Self>) {
        let tab = self.data.active_tab().map(|it| it.cwd.clone());
        let Some(cwd) = tab.or_else(|| self.data.cwd()) else {
            return;
        };
        self.note("restart language servers", cwd.display());
        self.change(
            "The language servers were not started again",
            "restart_servers",
            cwd.display().to_string(),
            move |backend| backend.restart_servers(&cwd),
            |this, (), cx| {
                let title = "The language servers start again";
                let message = "Until they have read the project, they know less.";
                this.show(NoticeLevel::Success, title, message.into(), cx);
            },
            cx,
        )
        .detach();
    }
}
