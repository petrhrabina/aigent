//! What the language servers say by themselves: what is wrong in the code of the folder that is worked
//! over, what they are at, and that one has failed. They say it far more often than anybody can read it, so
//! it is gathered for a while.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use gpui_kit::{Context, EventEmitter, Task};

use crate::known::Known;
use crate::{CodeProblems, FileDiagnostics, FilesEdit, Host, News, ServerWork};

/// How often the list of problems can be another. With each letter a server looks at the file anew.
const PROBLEMS: Duration = Duration::from_millis(300);

/// How often it is seen how far a server is.
const WORK: Duration = Duration::from_millis(100);

/// What of the news somebody else has to do something with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A server has looked at the file. An open one shows it in its text.
    Diagnostics(FileDiagnostics),
    /// The servers of the open documents of this folder can be others.
    Changed(PathBuf),
    /// They know more of the code in this folder.
    KnowMore(PathBuf),
    /// One does not run, and does not start by itself again.
    Failed {
        /// Of the plugin that starts it.
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    /// One waits for the edit of files, until [`Servers::answer_edit`].
    EditAsked {
        /// The folder.
        cwd: PathBuf,
        /// The number for the answer.
        id: u64,
        /// What it wants.
        edit: FilesEdit,
    },
}

/// The language servers, and what they say of the folder that the tools of the window work over. That it is
/// another is a `notify`.
pub struct Servers {
    host: Arc<dyn Host>,
    cwd: Option<PathBuf>,
    known: Known,
    problems: CodeProblems,
    showing_problems: Option<Task<()>>,
    /// All the works that go on, in all folders, in the order they began.
    all_works: Vec<(PathBuf, (u64, String), ServerWork)>,
    works: Vec<ServerWork>,
    showing_works: Option<Task<()>>,
}

impl EventEmitter<Event> for Servers {}

impl Servers {
    /// Over no folder yet, see [`Self::show`].
    pub fn new(host: Arc<dyn Host>, cx: &mut Context<Self>) -> Self {
        let mut news = host.news();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            host,
            cwd: None,
            known: Known::default(),
            problems: CodeProblems::default(),
            showing_problems: None,
            all_works: Vec::new(),
            works: Vec::new(),
            showing_works: None,
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Diagnostics(told) => self.on_diagnostics(told, cx),
            News::Work { cwd, id, work } => self.on_work(cwd, id, work, cx),
            News::Changed { cwd } => cx.emit(Event::Changed(cwd)),
            News::KnowMore { cwd } => cx.emit(Event::KnowMore(cwd)),
            News::Failed { name, why, .. } => cx.emit(Event::Failed { name, why }),
            News::EditAsked { cwd, id, edit } => {
                cx.emit(Event::EditAsked { cwd, id, edit });
            }
        }
    }

    /// What is wrong in the code of the folder.
    #[must_use]
    pub fn problems(&self) -> &CodeProblems {
        &self.problems
    }

    /// What the servers of the folder are at, the one that says the most first.
    #[must_use]
    pub fn works(&self) -> &[ServerWork] {
        &self.works
    }

    /// What is known of a file in any folder, for a document that was just opened. Its text is that of the
    /// disk, which the lists speak of: the numbers in them are of an earlier opening, so they are left out.
    #[must_use]
    pub fn of_file(&self, cwd: &Path, path: &str) -> Vec<FileDiagnostics> {
        let mut known = self.known.of_file(cwd, path);
        for told in &mut known {
            told.revision = None;
        }
        known
    }

    /// The tools work over another folder now, or over none.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.cwd != cwd {
            self.cwd = cwd;
            self.renew_problems();
            self.works = self.works_now();
            cx.notify();
        }
    }

    /// Starts the servers of a folder again.
    pub fn restart(&self, cwd: &Path) {
        self.host.restart(cwd);
    }

    /// Tells a server the end of [`Event::EditAsked`], and why it was not done.
    pub fn answer_edit(&self, cwd: &Path, id: u64, failure: Option<String>) {
        self.host.answer_edit(cwd, id, failure);
    }

    fn on_diagnostics(&mut self, told: FileDiagnostics, cx: &mut Context<Self>) {
        let is_shown = self.cwd.as_ref() == Some(&told.cwd);
        cx.emit(Event::Diagnostics(told.clone()));
        let is_new = self.known.keep(told);
        if is_new && is_shown && self.showing_problems.is_none() {
            self.showing_problems = Some(cx.spawn(async |this, cx| {
                cx.background_executor().timer(PROBLEMS).await;
                let shown = this.update(cx, |this, cx| {
                    this.showing_problems = None;
                    this.renew_problems();
                    cx.notify();
                });
                after_the_end(shown);
            }));
        }
    }

    fn renew_problems(&mut self) {
        let version = self.problems.version;
        self.problems = match &self.cwd {
            Some(cwd) => self.known.problems(cwd, version),
            None => CodeProblems {
                version: version + 1,
                ..CodeProblems::default()
            },
        };
    }

    fn on_work(
        &mut self,
        cwd: PathBuf,
        id: (u64, String),
        work: Option<ServerWork>,
        cx: &mut Context<Self>,
    ) {
        let is_shown = self.cwd.as_ref() == Some(&cwd);
        let works = &mut self.all_works;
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
        if is_shown && self.showing_works.is_none() {
            self.showing_works = Some(cx.spawn(async |this, cx| {
                cx.background_executor().timer(WORK).await;
                let shown = this.update(cx, |this, cx| {
                    this.showing_works = None;
                    let now = this.works_now();
                    if now != this.works {
                        this.works = now;
                        cx.notify();
                    }
                });
                after_the_end(shown);
            }));
        }
    }

    /// The last one to begin is the first.
    fn works_now(&self) -> Vec<ServerWork> {
        let works = self.all_works.iter().rev();
        let works = works.filter(|(of, ..)| Some(of) == self.cwd.as_ref());
        let mut works: Vec<_> = works.map(|(.., work)| work.clone()).collect();
        // One that says how much is left says more than the others.
        works.sort_by_key(|it| Reverse(it.percent.is_some()));
        works
    }
}

fn after_the_end(shown: gpui_kit::Result<()>) {
    if let Err(error) = shown {
        tracing::debug!(%error, "the word of a language server came after the window was closed");
    }
}
