//! A parsed file, and the names in it.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::{Attribute, Item, Meta};

pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) lines: usize,
    /// The items, without those that only tests build.
    pub(crate) items: Vec<Item>,
    /// Every name in the file, tests included.
    pub(crate) names: HashSet<String>,
    /// The names in the examples of its docs, which use the crate from outside.
    pub(crate) examples: HashSet<String>,
}

impl Source {
    pub(crate) fn read(root: &Path, path: PathBuf) -> Result<Self> {
        let text = std::fs::read_to_string(root.join(&path))
            .with_context(|| path.display().to_string())?;
        Self::parse(path, &text)
    }

    pub(crate) fn parse(path: PathBuf, text: &str) -> Result<Self> {
        let file =
            syn::parse_file(text).with_context(|| path.display().to_string())?;
        let mut names = HashSet::new();
        names_in(file.to_token_stream(), &mut names);
        let mut examples = HashSet::new();
        names_in_examples(text, &mut examples);
        Ok(Self {
            path,
            lines: text.lines().count(),
            items: without_tests(file.items),
            names,
            examples,
        })
    }
}

fn without_tests(items: Vec<Item>) -> Vec<Item> {
    let mut kept = Vec::new();
    for mut item in items {
        if is_for_tests(attributes(&item)) {
            continue;
        }
        if let Item::Mod(module) = &mut item
            && let Some((_, inside)) = &mut module.content
        {
            *inside = without_tests(std::mem::take(inside));
        }
        kept.push(item);
    }
    kept
}

/// Whether the attributes have `#[cfg(test)]` or `#[test]`.
fn is_for_tests(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| match &attribute.meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => {
            list.path.is_ident("cfg") && list.tokens.to_string() == "test"
        }
        Meta::NameValue(_) => false,
    })
}

pub(crate) fn attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

/// Adds the names in `tokens`, and those in the strings of attributes: serde's `with = "module"`
/// names one. Docs are left out.
pub(crate) fn names_in(tokens: TokenStream, into: &mut HashSet<String>) {
    let mut is_attribute = false;
    for token in tokens {
        match token {
            TokenTree::Ident(name) => {
                into.insert(name.to_string().trim_start_matches("r#").to_string());
            }
            TokenTree::Group(group)
                if is_attribute && group.delimiter() == Delimiter::Bracket =>
            {
                let text = group.stream().to_string();
                if !text.starts_with("doc") {
                    words_in(&text, into);
                }
            }
            TokenTree::Group(group) => names_in(group.stream(), into),
            TokenTree::Punct(sign) if sign.as_char() == '#' => {
                is_attribute = true;
                continue;
            }
            TokenTree::Punct(sign) if sign.as_char() == '!' && is_attribute => {
                continue;
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
        is_attribute = false;
    }
}

fn words_in(text: &str, into: &mut HashSet<String>) {
    let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
    into.extend(words.filter(|word| !word.is_empty()).map(str::to_string));
}

/// Adds the names in the examples of the docs, which are built as a crate of their own.
fn names_in_examples(text: &str, into: &mut HashSet<String>) {
    let mut is_example = false;
    for line in text.lines() {
        let line = line.trim_start();
        let Some(doc) = line
            .strip_prefix("///")
            .or_else(|| line.strip_prefix("//!"))
        else {
            is_example = false;
            continue;
        };
        if doc.trim_start().starts_with("```") {
            is_example = !is_example;
        } else if is_example {
            words_in(doc, into);
        }
    }
}
