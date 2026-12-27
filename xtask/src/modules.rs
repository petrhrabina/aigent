//! The modules of a crate, one a file, and what each uses of the others.

use std::{collections::BTreeMap, path::Path};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;

use crate::{graph::Links, source::Source, workspace::Crate};

pub(crate) struct Modules<'a> {
    /// By name, `panel::view`, without the crate's root: it declares all the others.
    pub(crate) files: BTreeMap<String, &'a Source>,
    /// How many paths of a module lead into another.
    pub(crate) uses: Links<usize>,
}

impl<'a> Modules<'a> {
    pub(crate) fn of(from: &'a Crate) -> Self {
        let mut files: BTreeMap<String, &Source> = from
            .library
            .iter()
            .map(|source| (module_name(from, &source.path), source))
            .collect();
        files.remove("");
        let mut uses = Links::new();
        for (name, source) in &files {
            let mut paths = Vec::new();
            for item in &source.items {
                paths_in(item.to_token_stream(), &mut paths);
            }
            let used = uses.entry(name.clone()).or_default();
            for path in paths {
                if let Some(to) = resolve(&files, name, &path)
                    && to != *name
                {
                    *used.entry(to).or_insert(0) += 1;
                }
            }
        }
        Self { files, uses }
    }

    /// The modules that use `name`, with how many paths.
    pub(crate) fn users(
        &self,
        name: &str,
    ) -> impl Iterator<Item = (&String, usize)> {
        self.uses
            .iter()
            .filter_map(move |(user, used)| Some((user, *used.get(name)?)))
    }
}

fn module_name(from: &Crate, path: &Path) -> String {
    if path == from.root {
        return String::new();
    }
    let inside = path
        .strip_prefix(from.dir.join("src"))
        .unwrap_or(path)
        .with_extension("");
    let mut parts: Vec<_> = inside
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    if parts.last().is_some_and(|last| last == "mod") {
        parts.pop();
    }
    parts.join("::")
}

/// The module `path` leads into, seen from the module `at`. None if it leads out of the crate
/// or only to its root.
fn resolve(
    files: &BTreeMap<String, &Source>,
    at: &str,
    path: &[String],
) -> Option<String> {
    let mut module: Vec<&str> = at.split("::").collect();
    let mut rest = path;
    match rest.first()?.as_str() {
        "crate" => (module, rest) = (Vec::new(), &rest[1..]),
        "self" => rest = &rest[1..],
        "super" => {}
        // A path may start at a module below this one.
        child if files.contains_key(&format!("{at}::{child}")) => {}
        _ => return None,
    }
    while let Some((step, after)) = rest.split_first() {
        if step == "super" {
            module.pop();
        } else {
            module.push(step);
            if !files.contains_key(&module.join("::")) {
                module.pop();
                break;
            }
        }
        rest = after;
    }
    Some(module.join("::")).filter(|name| !name.is_empty())
}

/// Adds every path of more than one name in `tokens`, one for each leaf of a `use` tree. Reads
/// tokens and not the syntax tree, for the paths in macro calls.
fn paths_in(tokens: TokenStream, into: &mut Vec<Vec<String>>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0;
    while at < tokens.len() {
        match &tokens[at] {
            TokenTree::Ident(_) => at = path_at(&tokens, at, &[], into),
            TokenTree::Group(group) => {
                paths_in(group.stream(), into);
                at += 1;
            }
            _ => at += 1,
        }
    }
}

/// Reads the path at `at`, which continues `before`, and returns where it ends.
fn path_at(
    tokens: &[TokenTree],
    mut at: usize,
    before: &[String],
    into: &mut Vec<Vec<String>>,
) -> usize {
    let is_colon = |at: usize| matches!(tokens.get(at), Some(TokenTree::Punct(p)) if p.as_char() == ':');
    let mut path = before.to_vec();
    while let Some(TokenTree::Ident(name)) = tokens.get(at) {
        path.push(name.to_string());
        at += 1;
        if !(is_colon(at) && is_colon(at + 1)) {
            break;
        }
        at += 2;
        if let Some(TokenTree::Group(group)) = tokens.get(at)
            && group.delimiter() == Delimiter::Brace
        {
            let tree: Vec<TokenTree> = group.stream().into_iter().collect();
            for leaf in tree.split(
                |token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','),
            ) {
                if !leaf.is_empty() {
                    path_at(leaf, 0, &path, into);
                }
            }
            return at + 1;
        }
    }
    if path.len() > 1 {
        into.push(path);
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn krate(files: &[(&str, &str)]) -> Crate {
        Crate {
            name: "shell".into(),
            dir: "crates/shell".into(),
            root: "crates/shell/src/shell.rs".into(),
            deps: Vec::new(),
            library: files
                .iter()
                .map(|(path, text)| {
                    Source::parse(format!("crates/shell/src/{path}").into(), text)
                        .unwrap()
                })
                .collect(),
            others: Vec::new(),
        }
    }

    #[test]
    fn a_module_uses_what_its_paths_lead_into() {
        let shell = krate(&[
            ("shell.rs", "pub mod panel; pub mod tab;"),
            (
                "tab.rs",
                "use crate::{panel::{self, view::View}, other}; fn f() { g!(crate::panel::X) }",
            ),
            ("panel/mod.rs", "mod view; pub use view::View;"),
            (
                "panel/view.rs",
                "use super::super::tab; #[cfg(test)] mod tests { use crate::panel::X; }",
            ),
        ]);
        let modules = Modules::of(&shell);
        let uses = |name: &str| -> Vec<(&str, usize)> {
            modules.uses[name]
                .iter()
                .map(|(to, times)| (to.as_str(), *times))
                .collect()
        };
        assert_eq!(uses("tab"), [("panel", 2), ("panel::view", 1)]);
        assert_eq!(uses("panel"), [("panel::view", 1)]);
        assert_eq!(uses("panel::view"), [("tab", 1)]);
        assert_eq!(modules.users("tab").count(), 1);
    }
}
