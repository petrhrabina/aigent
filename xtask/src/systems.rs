//! The code that is for one system alone.
//!
//! Aigent is an application for macOS. It is built for Linux so that its tests can run there, and
//! they are to see what the user sees: the keys, the labels and the windows of macOS. What asks for
//! the system is `target_os`, `target_family`, `unix` or `windows` in a `cfg`.

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::{
    Attribute, Item, Macro, Meta,
    spanned::Spanned,
    visit::{self, Visit},
};

use crate::source::Source;

pub(crate) struct Branch {
    /// What it is in: a function or another item, and which of its branches it is, from 1.
    pub(crate) within: String,
    pub(crate) number: usize,
    pub(crate) at: Span,
}

pub(crate) fn branches(source: &Source) -> Vec<Branch> {
    let mut finder = Finder::default();
    source
        .items
        .iter()
        .for_each(|item: &Item| finder.visit_item(item));
    finder.found
}

#[derive(Default)]
struct Finder {
    within: String,
    found: Vec<Branch>,
}

impl Finder {
    fn found(&mut self, at: Span) {
        let is_beside = |branch: &&Branch| branch.within == self.within;
        let number = self.found.iter().filter(is_beside).count() + 1;
        self.found.push(Branch {
            within: self.within.clone(),
            number,
            at,
        });
    }

    fn named(&mut self, name: String, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.within, name);
        visit(self);
        self.within = before;
    }
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.named(item.sig.ident.to_string(), |finder| {
            visit::visit_item_fn(finder, item);
        });
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.named(item.sig.ident.to_string(), |finder| {
            visit::visit_impl_item_fn(finder, item);
        });
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.named(item.ident.to_string(), |finder| {
            visit::visit_item_const(finder, item);
        });
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.named(item.ident.to_string(), |finder| {
            visit::visit_item_enum(finder, item);
        });
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.named(item.ident.to_string(), |finder| {
            visit::visit_item_struct(finder, item);
        });
    }

    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        if let Meta::List(list) = &attribute.meta
            && (list.path.is_ident("cfg") || list.path.is_ident("cfg_attr"))
            && asks_for_a_system(list.tokens.clone())
            && !is_for_tests(list.tokens.clone())
        {
            self.found(attribute.span());
        }
    }

    fn visit_macro(&mut self, called: &'ast Macro) {
        if called.path.is_ident("cfg") && asks_for_a_system(called.tokens.clone()) {
            self.found(called.span());
        } else {
            self.in_tokens(called.tokens.clone());
        }
    }
}

impl Finder {
    /// The `cfg!(…)` in what another macro is given.
    fn in_tokens(&mut self, tokens: TokenStream) {
        let mut before = [None, None];
        for token in tokens {
            if let TokenTree::Group(group) = &token {
                let is_cfg =
                    before == [Some("cfg".to_string()), Some("!".to_string())];
                if is_cfg && asks_for_a_system(group.stream()) {
                    self.found(group.span());
                } else {
                    self.in_tokens(group.stream());
                }
            }
            before = [before[1].take(), Some(token.to_string())];
        }
    }
}

fn asks_for_a_system(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Group(group) => asks_for_a_system(group.stream()),
        TokenTree::Ident(name) => ["target_os", "target_family", "unix", "windows"]
            .iter()
            .any(|system| name == system),
        _ => false,
    })
}

/// Whether it is built for tests alone, as `all(test, target_os = "linux")` is.
fn is_for_tests(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Group(group) => is_for_tests(group.stream()),
        TokenTree::Ident(name) => name == "test",
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::branches;
    use crate::source::Source;

    fn found(text: &str) -> Vec<(String, usize)> {
        let source = Source::parse("a.rs".into(), text).unwrap();
        branches(&source)
            .into_iter()
            .map(|branch| (branch.within, branch.number))
            .collect()
    }

    #[test]
    fn what_asks_for_the_system_is_found() {
        for text in [
            "fn a() { if cfg!(target_os = \"macos\") {} }",
            "fn a() { let b = if cfg!(not(target_os = \"macos\")) { 1 } else { 2 }; }",
            "#[cfg(all(unix, not(target_os = \"macos\")))] fn a() {}",
            "fn a() { #[cfg(windows)] let b = 1; }",
            "fn a() { #[cfg(target_family = \"unix\")] b(); }",
            "fn a() { println!(\"{}\", cfg!(target_os = \"linux\")); }",
            "#[cfg_attr(target_os = \"linux\", allow(dead_code))] fn a() {}",
            "impl B { #[cfg(target_os = \"linux\")] fn a() {} }",
        ] {
            assert_eq!(found(text), [("a".to_string(), 1)], "{text}");
        }
        assert_eq!(
            found("enum Command { #[cfg(target_os = \"macos\")] Install }"),
            [("Command".to_string(), 1)]
        );
    }

    #[test]
    fn what_does_not_is_not() {
        for text in [
            "fn a() { if cfg!(debug_assertions) {} }",
            "#[cfg(feature = \"windows\")] fn a() {}",
            "fn a() { let windows = windows.get(); }",
            "fn a() { println!(\"target_os\"); }",
            "#[cfg(all(test, target_os = \"linux\"))] fn a() {}",
            "#[cfg(test)] mod tests { #[cfg(target_os = \"linux\")] fn a() {} }",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn the_branches_of_a_function_are_counted() {
        let text = "fn a() { cfg!(unix); cfg!(windows); } fn b() { cfg!(unix); }";
        let found = found(text);
        let found: Vec<_> = found.iter().map(|(a, n)| (a.as_str(), *n)).collect();
        assert_eq!(found, [("a", 1), ("a", 2), ("b", 1)]);
    }
}
