//! The languages of the open files. A file opens without waiting for its colours, and gets them when
//! its grammar is here.

use document::LineEnding;
use gpui_kit::{AppContext, Context};
use language::{Language, Source};

use crate::loading::observe;
use crate::{AppState, update};

impl AppState {
    /// The language of the selected file is another one than its name says. Until it is closed.
    pub fn set_language(
        &mut self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        let Some((tab, document)) = self.active_document() else {
            return;
        };
        self.note("set language", format!("{} {}", tab.path, language.name));
        document.update(cx, |document, cx| document.set_language(language, cx));
        if document.read(cx).state().too_large.is_none() {
            self.need_grammar(language, cx);
        }
        self.changed(cx);
    }

    /// Ends all lines of the selected file so.
    pub fn set_line_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document() {
            self.note("set line ending", format!("{} {ending:?}", tab.path));
            document.update(cx, |it, cx| it.set_line_ending(ending, cx));
            self.changed(cx);
        }
    }

    /// Gets the grammar of the language, unless the kit has it or it is on its way.
    pub(crate) fn need_grammar(
        &mut self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        const OPERATION: &str = "grammars";
        let name = language.kit_name();
        if !matches!(language.source, Source::Release { .. })
            || document::has_grammar(language)
            || self.grammars.contains_key(name)
        {
            return;
        }
        let backend = self.backend();
        let loading = cx.spawn(async move |this, cx| {
            let loading = cx.background_spawn(async move {
                observe(backend.as_ref(), OPERATION, language.name, false, |it| {
                    it.grammars(language)
                })
            });
            let loaded = loading.await;
            update(&this, cx, |this, cx| {
                // One that has none now can have it with the next file.
                this.grammars.remove(name);
                match loaded {
                    Ok(grammars) if grammars.is_empty() => {}
                    Ok(grammars) => {
                        document::add_grammars(grammars);
                        this.show_colours(language, cx);
                        // A diff can have been waiting for it.
                        this.changed(cx);
                    }
                    // Each file would tell the same.
                    Err(error) => {
                        if this.known_problems.insert(error.message.clone()) {
                            this.report("No colours", &error, cx);
                        }
                    }
                }
            });
        });
        self.grammars.insert(name, loading);
    }

    /// The open files of the language take their colours over.
    fn show_colours(&self, language: &Language, cx: &mut Context<Self>) {
        let documents = self.data.files.values();
        for document in documents.filter_map(|it| it.document.ready()) {
            document.update(cx, |document, cx| {
                if document.language().kit_name() == language.kit_name() {
                    document.grammar_is_here(cx);
                }
            });
        }
    }
}
