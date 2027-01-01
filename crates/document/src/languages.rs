//! The languages of our table in the kit: their grammars and the rules of editing. The kit gets each
//! one with its first file, not all at the start.

use std::collections::HashSet;

use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
use gpui_kit::component::input::language_config::LanguageConfig;
use gpui_kit::component::input::{
    AutoClosingPair, BracketPair, IndentationRules, SyntaxContext, TabSize,
    set_language_config,
};
use gpui_kit::{App, Global};
use language::{Grammar, Indent, Language, Source};
use regex::Regex;

/// The names in the kit whose rules were given to it.
#[derive(Default)]
struct Known(HashSet<&'static str>);

impl Global for Known {}

/// Tells the kit of the language, unless it knows it already.
pub(crate) fn introduce(language: &Language, cx: &mut App) {
    let name = language.kit_name();
    if !cx.default_global::<Known>().0.insert(name) {
        return;
    }
    // Under its own name, before its grammar is here. The kit would take an unknown `scss` for
    // `css`, and its rules with it.
    let registry = LanguageRegistry::singleton();
    if !matches!(language.source, Source::Kit(_)) && !is_registered(name) {
        registry.register(name, &GrammarConfig::plain(name));
    }
    match rules(language) {
        Ok(rules) => set_language_config(name, rules, cx),
        Err(error) => {
            tracing::error!(language = language.name, %error, "the rules are left out");
        }
    }
}

fn is_registered(name: &str) -> bool {
    let known = LanguageRegistry::singleton().language(name);
    known.is_some_and(|it| it.name == name)
}

/// Whether the kit has the grammar of the language.
#[must_use]
pub fn has_grammar(language: &Language) -> bool {
    let known = LanguageRegistry::singleton().language(language.kit_name());
    known.is_some_and(|it| it.has_grammar())
}

/// Gives the grammars to the kit, the ones used inside of another first. An open document takes its
/// one over by [`crate::Document::grammar_is_here`].
pub(crate) fn add_grammars(grammars: Vec<Grammar>) {
    for grammar in grammars {
        if has_grammar(grammar.of) {
            continue;
        }
        let name = grammar.of.kit_name();
        let config = GrammarConfig::new(
            name,
            grammar.language,
            // The kit finds them by the names in the query.
            Vec::new(),
            &grammar.highlights,
            &grammar.injections,
            "",
        );
        LanguageRegistry::singleton().register(name, &config);
    }
}

fn rules(language: &Language) -> Result<LanguageConfig, regex::Error> {
    let not_in_text = [SyntaxContext::String, SyntaxContext::Comment];
    let brackets = language.brackets.iter();
    let brackets = brackets.map(|(open, close)| BracketPair::new(*open, *close));
    let quotes = language.quotes.chars().map(|quote| {
        let quote = quote.to_string();
        AutoClosingPair::new(quote.clone(), quote)
    });
    let closing = language.brackets.iter();
    let closing = closing.map(|(open, close)| AutoClosingPair::new(*open, *close));
    let closing = closing.chain(quotes).map(|it| it.not_in(not_in_text));
    let rules = LanguageConfig::default()
        .brackets(brackets)
        .auto_closing_pairs(closing);
    let Some(opens) = language.opens else {
        return Ok(rules);
    };
    // The expressions take the place of the brackets, so they have them too.
    Ok(rules.indentation_rules(IndentationRules::new(
        Regex::new(&format!(r"[\{{\(\[]\s*$|{opens}"))?,
        Regex::new(r"^\s*[\}\)\]]")?,
    )))
}

/// The indent as the editor has it.
pub(crate) fn tab_size(indent: Indent) -> TabSize {
    match indent {
        Indent::Tab => TabSize {
            tab_size: 4,
            hard_tabs: true,
        },
        Indent::Spaces(count) => TabSize {
            tab_size: usize::from(count),
            hard_tabs: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use grammars::{Grammars, Release};
    use process::Environment;

    use super::*;

    /// A diff can ask for the colours before a file of the language is open.
    #[gpui_kit::test]
    fn a_language_keeps_the_grammar_that_came_before_it(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let csv = Language::called("csv").unwrap();
        // It is compiled here, so nothing is read or downloaded.
        let release = Release::current("test", Environment::inherited());
        let Ok(loaded) = Grammars::new("/none".into(), release).load(csv) else {
            panic!("CSV has no grammar");
        };
        add_grammars(loaded);
        assert!(has_grammar(csv));
        cx.update(|cx| introduce(csv, cx));
        assert!(has_grammar(csv));
    }
}
