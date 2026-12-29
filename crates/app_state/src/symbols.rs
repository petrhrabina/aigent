//! The symbols of the open file and of the whole project, for the palette.

use std::sync::Arc;
use std::time::Duration;

use domain::Symbol;
use gpui_kit::{AppContext as _, Context, Task};

use crate::code_data::SymbolsOf;
use crate::data::{EditorTab, Loadable, Reveal, SymbolSearch};
use crate::places::error_of;
use crate::{AppState, update};

/// How many symbols the palette gets for one query, the best ones.
const MOST: usize = 100;

/// How long the question about the whole project waits for the next letter.
const PAUSE: Duration = Duration::from_millis(200);

/// The symbols of the text with this number in the file of the tab. The palette goes through them
/// with each letter, so the server is asked only once.
#[derive(Default)]
pub(crate) struct SymbolList {
    of: Option<(EditorTab, u64)>,
    /// `None` until the answer comes.
    all: Option<Arc<Vec<Symbol>>>,
    asking: Option<Task<()>>,
    matching: Option<Task<()>>,
}

impl AppState {
    /// Finds symbols by the letters of their names, until [`Self::stop_finding_symbols`]. Without a
    /// query it gives those of the file in the order of the text, and none of the project.
    pub fn find_symbols(
        &mut self,
        of: SymbolsOf,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let before = self.data.symbols.query.replace((of, query.clone()));
        let was = before.as_ref().map(|(of, _)| *of);
        if was != Some(of) {
            self.note("find symbols", format!("{of:?}"));
            self.data.symbols.found = Loadable::Loading;
        } else if before.is_some_and(|(_, before)| before == query) {
            return;
        }
        match of {
            SymbolsOf::File => self.find_in_file(cx),
            SymbolsOf::Project => self.find_in_project(query, cx),
        }
        self.changed(cx);
    }

    fn find_in_file(&mut self, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document() else {
            self.data.symbols.found = Loadable::Ready(Vec::new());
            return;
        };
        let of = (tab, document.read(cx).revision());
        if self.symbol_list.of.as_ref() == Some(&of) {
            // When they are on their way, the answer goes on with the query of that time.
            return self.match_symbols(cx);
        }
        let asked = document.update(cx, |document, cx| {
            document.ask("symbols", |it| it.symbols(), cx)
        });
        let asking = cx.spawn(async move |this, cx| {
            let answer = asked.await;
            update(&this, cx, |this, cx| {
                match answer {
                    Ok(all) => {
                        this.symbol_list.all = Some(Arc::new(all));
                        this.match_symbols(cx);
                    }
                    Err(error) => {
                        this.symbol_list.of = None;
                        this.data.symbols.found = Loadable::Failed(error_of(error));
                    }
                }
                this.changed(cx);
            });
        });
        self.symbol_list = SymbolList {
            of: Some(of),
            asking: Some(asking),
            ..SymbolList::default()
        };
    }

    fn match_symbols(&mut self, cx: &mut Context<Self>) {
        let Some((SymbolsOf::File, query)) = self.data.symbols.query.clone() else {
            return;
        };
        let Some(all) = self.symbol_list.all.clone() else {
            return;
        };
        if query.is_empty() {
            self.symbol_list.matching = None;
            let first = all.iter().take(MOST).cloned().collect();
            self.data.symbols.found = Loadable::Ready(first);
            return;
        }
        self.symbol_list.matching = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                let names = all.iter().map(|it| it.name.as_str());
                let best = text_util::fuzzy::best(&query, names, MOST);
                // Their order is that of the match now, so their depth says nothing.
                let found = best.into_iter().map(|at| Symbol {
                    depth: 0,
                    ..all[at].clone()
                });
                found.collect()
            });
            let found = found.await;
            update(&this, cx, |this, cx| {
                this.data.symbols.found = Loadable::Ready(found);
                this.changed(cx);
            });
        }));
    }

    fn find_in_project(&mut self, query: String, cx: &mut Context<Self>) {
        self.symbol_list = SymbolList::default();
        let document = self.active_document().map(|(_, document)| document);
        let Some(document) = document.filter(|_| !query.is_empty()) else {
            self.data.symbols.found = Loadable::Ready(Vec::new());
            return;
        };
        if self.data.symbols.found.items().is_empty() {
            self.data.symbols.found = Loadable::Loading;
        }
        // A new query drops this one, which gives the question up at the server too.
        self.symbol_list.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let asked = document.update(cx, |document, cx| {
                document.ask("project symbols", |it| it.find_symbols(&query), cx)
            });
            let answer = asked.await;
            update(&this, cx, |this, cx| {
                this.data.symbols.found = match answer {
                    Ok(mut found) => {
                        found.truncate(MOST);
                        Loadable::Ready(found)
                    }
                    Err(error) => Loadable::Failed(error_of(error)),
                };
                this.changed(cx);
            });
        }));
    }

    /// The palette is closed or in another mode.
    pub fn stop_finding_symbols(&mut self, cx: &mut Context<Self>) {
        if self.data.symbols.query.is_some() {
            self.data.symbols = SymbolSearch::default();
            self.symbol_list = SymbolList::default();
            self.changed(cx);
        }
    }

    /// Goes to a symbol that was found. The arrow back returns.
    pub fn go_to_symbol(&mut self, symbol: &Symbol, cx: &mut Context<Self>) {
        let Some(mut tab) = self.data.active_tab().cloned() else {
            return;
        };
        if let Some(path) = &symbol.path {
            tab.path.clone_from(path);
        }
        self.note("go to symbol", &tab.path);
        self.jump(tab, Reveal::Server(symbol.at), cx);
    }
}
