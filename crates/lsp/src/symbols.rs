//! The symbols of the open file and of the whole project, for the palette.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Task};
use loadable::Loadable;

use crate::{Error, Symbol};

/// How many symbols the palette gets for one query, the best ones.
const MOST: usize = 100;

/// How long the question about the whole project waits for the next letter.
const PAUSE: Duration = Duration::from_millis(200);

/// Whose symbols are looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolsOf {
    /// The open file.
    File,
    /// The whole project, by the servers of the open file.
    Project,
}

/// The document whose servers are asked, with its text of now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The folder of the document.
    pub cwd: PathBuf,
    /// Its path from there.
    pub path: String,
    /// The number of its text.
    pub revision: u64,
}

type Answer = Task<Result<Vec<Symbol>, Error>>;

/// What the palette looks for among the symbols, and what was found. That it is another is a `notify`.
#[derive(Default)]
pub struct Symbols {
    /// `None` while it looks for nothing.
    query: Option<(SymbolsOf, String)>,
    found: Loadable<Vec<Symbol>, Error>,
    /// The text whose symbols are in `all`. The palette goes through them with each letter, so the server is
    /// asked only once.
    source: Option<Source>,
    /// `None` until the answer comes.
    all: Option<Arc<Vec<Symbol>>>,
    asking: Option<Task<()>>,
    matching: Option<Task<()>>,
}

impl Symbols {
    /// Whose symbols are looked for, `None` when none are.
    #[must_use]
    pub fn of(&self) -> Option<SymbolsOf> {
        self.query.as_ref().map(|(of, _)| *of)
    }

    /// Those of the last query stay until the next ones are known.
    #[must_use]
    pub fn found(&self) -> &Loadable<Vec<Symbol>, Error> {
        &self.found
    }

    /// Finds symbols by the letters of their names, until [`Self::stop`]. Without a query it gives those of
    /// the file in the order of the text, and none of the project. `ask` asks the servers of the document,
    /// for a project by the query. Without a document there is nothing to find.
    pub fn find(
        &mut self,
        of: SymbolsOf,
        query: &str,
        source: Option<Source>,
        ask: impl FnOnce(&mut App) -> Answer + 'static,
        cx: &mut Context<Self>,
    ) {
        let was = self.query.replace((of, query.to_string()));
        if was.as_ref().map(|(of, _)| *of) != Some(of) {
            self.found = Loadable::Loading;
        } else if was.is_some_and(|(_, was)| was == query) {
            return;
        }
        match (of, source) {
            (_, None) => {
                self.forget();
                self.found = Loadable::Ready(Vec::new());
            }
            (SymbolsOf::File, Some(source)) => self.find_in_file(source, ask, cx),
            (SymbolsOf::Project, Some(_)) => self.find_in_project(query, ask, cx),
        }
        cx.notify();
    }

    fn find_in_file(
        &mut self,
        source: Source,
        ask: impl FnOnce(&mut App) -> Answer,
        cx: &mut Context<Self>,
    ) {
        if self.source.as_ref() == Some(&source) {
            // When they are on their way, the answer goes on with the query of that time.
            return self.match_all(cx);
        }
        self.forget();
        self.source = Some(source);
        let asked = ask(cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let taken = this.update(cx, |this, cx| {
                match answer {
                    Ok(all) => {
                        this.all = Some(Arc::new(all));
                        this.match_all(cx);
                    }
                    Err(error) => {
                        this.source = None;
                        this.found = Loadable::Failed(error);
                    }
                }
                cx.notify();
            });
            after_the_end(taken);
        }));
    }

    fn match_all(&mut self, cx: &mut Context<Self>) {
        let Some((SymbolsOf::File, query)) = self.query.clone() else {
            return;
        };
        let Some(all) = self.all.clone() else {
            return;
        };
        if query.is_empty() {
            self.matching = None;
            let first = all.iter().take(MOST).cloned().collect();
            self.found = Loadable::Ready(first);
            return;
        }
        self.matching = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                let names = all.iter().map(|it| it.name.as_str());
                let best = fuzzy::best(&query, names, MOST);
                // Their order is that of the match now, so their depth says nothing.
                let found = best.into_iter().map(|at| Symbol {
                    depth: 0,
                    ..all[at].clone()
                });
                found.collect()
            });
            let found = found.await;
            let taken = this.update(cx, |this, cx| {
                this.found = Loadable::Ready(found);
                cx.notify();
            });
            after_the_end(taken);
        }));
    }

    fn find_in_project(
        &mut self,
        query: &str,
        ask: impl FnOnce(&mut App) -> Answer + 'static,
        cx: &mut Context<Self>,
    ) {
        self.forget();
        if query.is_empty() {
            self.found = Loadable::Ready(Vec::new());
            return;
        }
        if self.found.items().is_empty() {
            self.found = Loadable::Loading;
        }
        // A new query drops this one, which gives the question up at the server too.
        self.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let answer = cx.update(ask).await;
            let taken = this.update(cx, |this, cx| {
                this.found = match answer {
                    Ok(mut found) => {
                        found.truncate(MOST);
                        Loadable::Ready(found)
                    }
                    Err(error) => Loadable::Failed(error),
                };
                cx.notify();
            });
            after_the_end(taken);
        }));
    }

    /// Drops what is known of a file, with the questions on their way.
    fn forget(&mut self) {
        self.source = None;
        self.all = None;
        self.asking = None;
        self.matching = None;
    }

    /// The palette is closed or looks for something else.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.query.is_some() {
            *self = Self::default();
            cx.notify();
        }
    }
}

fn after_the_end(taken: gpui_kit::Result<()>) {
    if let Err(error) = taken {
        tracing::debug!(%error, "symbols came after the window was closed");
    }
}
