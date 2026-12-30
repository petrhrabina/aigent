//! The symbols of the open file and of the whole project, for the palette: which document is asked, and where
//! one leads.

use gpui_kit::{Context, Entity, Task};
use lsp::{Source, Symbol, Symbols, SymbolsOf};

use crate::WindowState;
use crate::data::Reveal;

impl WindowState {
    /// What the palette looks for, and what was found.
    #[must_use]
    pub fn symbols(&self) -> &Entity<Symbols> {
        &self.symbols
    }

    /// Finds symbols by the letters of their names, until [`Self::stop_finding_symbols`]. Without a
    /// query it gives those of the file in the order of the text, and none of the project.
    pub fn find_symbols(
        &mut self,
        of: SymbolsOf,
        query: &str,
        cx: &mut Context<Self>,
    ) {
        if self.symbols.read(cx).of() != Some(of) {
            self.note("find symbols", format!("{of:?}"));
        }
        let active = self.active_document(cx);
        let source = active.as_ref().map(|(tab, document)| Source {
            cwd: tab.cwd.clone(),
            path: tab.path.clone(),
            revision: document.read(cx).revision(),
        });
        let asked = query.to_string();
        let ask = move |cx: &mut gpui_kit::App| match active {
            None => Task::ready(Ok(Vec::new())),
            Some((_, document)) => document.update(cx, |document, cx| match of {
                SymbolsOf::File => document.ask("symbols", |it| it.symbols(), cx),
                SymbolsOf::Project => {
                    let question =
                        |it: &dyn lsp::LanguageServers| it.find_symbols(&asked);
                    document.ask("project symbols", question, cx)
                }
            }),
        };
        self.symbols
            .update(cx, |it, cx| it.find(of, query, source, ask, cx));
    }

    /// The palette is closed or in another mode.
    pub fn stop_finding_symbols(&mut self, cx: &mut Context<Self>) {
        self.symbols.update(cx, Symbols::stop);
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
