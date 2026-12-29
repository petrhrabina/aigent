//! What a crate exports, who reads it, and which exports belong together.
//!
//! Two exports belong together when one crate reads both, or when one uses the other. A crate
//! that puts the application together reads everything and joins nothing. A crate whose exports
//! fall into groups that nothing joins is several crates: whoever needs one group builds again
//! after a change of the other.
//!
//! Names are compared, and not what they resolve to: that takes seconds and not the minutes of a
//! full analysis. Two things of one name count as one, so a group or an unused export can be
//! missed, and none is made up.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{Context, Result};
use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::{ImplItem, Item, UseTree, Visibility, spanned::Spanned};

use crate::{
    source::{Source, attributes, names_in},
    workspace::{Crate, Workspace},
};

/// The crates that put the application together. They come with the new window, see docs/plan.md.
const COMPOSERS: [&str; 2] = ["workbench", "app"];

/// Something `pub` in a library.
pub(crate) struct Export<'a> {
    pub(crate) name: String,
    pub(crate) source: &'a Source,
    /// Where its `pub` is, or its place in the group of a `pub use`.
    pub(crate) at: Span,
    /// For one of a group: the end of the `use`, and one that brings it alone.
    pub(crate) alone: Option<(Span, String)>,
    /// The names in what a user of it sees: its type, its fields, its arguments.
    shows: HashSet<String>,
}

/// The exports of `of` that no other crate names, nor its own tests, binaries and examples, and
/// that no used export shows.
pub(crate) fn unused<'a>(
    workspace: &'a Workspace,
    of: &'a Crate,
) -> Vec<Export<'a>> {
    let mut read: HashSet<&str> = HashSet::new();
    for other in workspace
        .crates
        .values()
        .filter(|other| other.name != of.name)
    {
        read.extend(
            other
                .library
                .iter()
                .flat_map(|source| &source.names)
                .map(String::as_str),
        );
        read.extend(
            other
                .others
                .iter()
                .flat_map(|source| &source.names)
                .map(String::as_str),
        );
    }
    read.extend(
        of.others
            .iter()
            .flat_map(|source| &source.names)
            .map(String::as_str),
    );
    read.extend(
        of.library
            .iter()
            .flat_map(|source| &source.examples)
            .map(String::as_str),
    );

    let mut found = Found::default();
    for source in &of.library {
        found.add(source, &source.items);
    }
    let mut read: HashSet<String> = read.into_iter().map(str::to_string).collect();
    read.extend(found.shown);
    // What a used export shows is used too, and so is what that shows.
    let mut unused = found.exports;
    loop {
        let (used, rest): (Vec<_>, Vec<_>) = unused
            .into_iter()
            .partition(|export| read.contains(&export.name));
        unused = rest;
        if used.is_empty() {
            return unused;
        }
        read.extend(used.into_iter().flat_map(|export| export.shows));
    }
}

#[derive(Default)]
struct Found<'a> {
    exports: Vec<Export<'a>>,
    /// The names that are used whatever reads them: in exported macros and in trait impls.
    shown: HashSet<String>,
}

impl<'a> Found<'a> {
    fn add(&mut self, source: &'a Source, items: &[Item]) {
        for item in items {
            match item {
                Item::Macro(item) => {
                    names_in(item.to_token_stream(), &mut self.shown)
                }
                Item::Impl(item) if item.trait_.is_some() => {
                    let mut header = item.clone();
                    header
                        .items
                        .retain(|inside| matches!(inside, ImplItem::Type(_)));
                    names_in(header.to_token_stream(), &mut self.shown);
                }
                Item::Impl(item) => {
                    for inside in &item.items {
                        let (visibility, name, shows) = match inside {
                            ImplItem::Fn(f) => {
                                (&f.vis, &f.sig.ident, f.sig.to_token_stream())
                            }
                            ImplItem::Const(c) => {
                                (&c.vis, &c.ident, c.ty.to_token_stream())
                            }
                            _ => continue,
                        };
                        self.export(source, visibility, name.to_string(), shows);
                    }
                }
                Item::Use(item) => {
                    if let Visibility::Public(public) = &item.vis {
                        let is_group = matches!(last(&item.tree), UseTree::Group(_));
                        let mut leaves = Vec::new();
                        leaves_of(&item.tree, "", &mut leaves);
                        for leaf in leaves {
                            let attributes = item
                                .attrs
                                .iter()
                                .map(|a| format!("{}\n", a.to_token_stream()));
                            let attributes: String = attributes.collect();
                            let alone = format!(
                                "\n{attributes}pub(crate) use {};",
                                leaf.path
                            );
                            self.exports.push(Export {
                                name: leaf.name,
                                source,
                                at: if is_group { leaf.at } else { public.span() },
                                alone: is_group
                                    .then(|| (item.semi_token.span(), alone)),
                                shows: HashSet::new(),
                            });
                        }
                    }
                    // A thing exported by another name is used under its own.
                    renamed(&item.tree, &mut self.shown);
                }
                Item::Mod(item) => {
                    let name = item.ident.to_string();
                    self.export(source, &item.vis, name, TokenStream::new());
                    if let Some((_, inside)) = &item.content {
                        self.add(source, inside);
                    }
                }
                _ if is_linked(item) => {}
                _ => {
                    if let Some((visibility, name, shows)) = parts(item) {
                        self.export(source, visibility, name, shows);
                    }
                }
            }
        }
    }

    fn export(
        &mut self,
        source: &'a Source,
        visibility: &Visibility,
        name: String,
        shows: TokenStream,
    ) {
        if let Visibility::Public(public) = visibility {
            let mut shown = HashSet::new();
            names_in(shows, &mut shown);
            self.exports.push(Export {
                name,
                source,
                at: public.span(),
                alone: None,
                shows: shown,
            });
        }
    }
}

/// Whether the linker finds the item by name.
fn is_linked(item: &Item) -> bool {
    attributes(item).iter().any(|attribute| {
        let text = attribute.to_token_stream().to_string();
        text.contains("no_mangle") || text.contains("export_name")
    })
}

/// An item's visibility and name, and what a user of it sees.
fn parts(item: &Item) -> Option<(&Visibility, String, TokenStream)> {
    Some(match item {
        Item::Const(i) => (&i.vis, i.ident.to_string(), i.ty.to_token_stream()),
        Item::Static(i) => (&i.vis, i.ident.to_string(), i.ty.to_token_stream()),
        Item::Fn(i) => (&i.vis, i.sig.ident.to_string(), i.sig.to_token_stream()),
        Item::Enum(i) => (&i.vis, i.ident.to_string(), i.to_token_stream()),
        Item::Struct(i) => (&i.vis, i.ident.to_string(), i.to_token_stream()),
        Item::Union(i) => (&i.vis, i.ident.to_string(), i.to_token_stream()),
        Item::Trait(i) => (&i.vis, i.ident.to_string(), i.to_token_stream()),
        Item::Type(i) => (&i.vis, i.ident.to_string(), i.to_token_stream()),
        _ => return None,
    })
}

/// A name that a `use` brings, with the whole path to it.
struct Leaf {
    name: String,
    path: String,
    at: Span,
}

/// What is at the end of a path in a `use`.
fn last(tree: &UseTree) -> &UseTree {
    match tree {
        UseTree::Path(path) => last(&path.tree),
        tree => tree,
    }
}

/// Adds the names a `use` brings. What a glob brings is not known.
fn leaves_of(tree: &UseTree, before: &str, into: &mut Vec<Leaf>) {
    let at = tree.span();
    let (mut tree, mut path) = (tree, before.to_string());
    while let UseTree::Path(step) = tree {
        path.push_str(&format!("{}::", step.ident));
        tree = &step.tree;
    }
    let name = match tree {
        UseTree::Group(group) => {
            group
                .items
                .iter()
                .for_each(|tree| leaves_of(tree, &path, into));
            return;
        }
        UseTree::Name(name) if name.ident == "self" => {
            path.truncate(path.len() - "::".len());
            into.push(Leaf {
                name: path.rsplit("::").next().unwrap_or_default().into(),
                path,
                at,
            });
            return;
        }
        UseTree::Name(name) => name.ident.to_string(),
        UseTree::Rename(rename) => {
            path.push_str(&format!("{} as ", rename.ident));
            rename.rename.to_string()
        }
        UseTree::Glob(_) | UseTree::Path(_) => return,
    };
    path.push_str(&name);
    into.push(Leaf { name, path, at });
}

fn renamed(tree: &UseTree, into: &mut HashSet<String>) {
    match tree {
        UseTree::Path(path) => renamed(&path.tree, into),
        UseTree::Rename(rename) => {
            into.insert(rename.ident.to_string());
        }
        UseTree::Group(group) => {
            group.items.iter().for_each(|tree| renamed(tree, into))
        }
        UseTree::Name(_) | UseTree::Glob(_) => {}
    }
}

/// Exports that belong together, with what only they use.
pub(crate) struct Group {
    pub(crate) names: BTreeSet<String>,
    /// Of `names`, those another crate reads, with the crates.
    pub(crate) read: BTreeMap<String, BTreeSet<String>>,
    pub(crate) lines: usize,
}

/// The groups of `of` that other crates read, the largest first.
pub(crate) fn groups(workspace: &Workspace, of: &Crate) -> Vec<Group> {
    // Each name with the lines and the names of its items: the type's own and its impls.
    let mut items: BTreeMap<String, (usize, HashSet<String>)> = BTreeMap::new();
    let mut public = BTreeSet::new();
    for source in &of.library {
        collect(&source.items, &mut items, &mut public);
    }
    let known: BTreeSet<String> = items.keys().cloned().collect();
    let mut groups: Vec<Group> = Vec::new();
    let join = |groups: &mut Vec<Group>, new: Group| {
        let (mut joined, rest): (Vec<_>, Vec<_>) = std::mem::take(groups)
            .into_iter()
            .partition(|group| !group.names.is_disjoint(&new.names));
        *groups = rest;
        joined.push(new);
        let mut all = Group {
            names: BTreeSet::new(),
            read: BTreeMap::new(),
            lines: 0,
        };
        for group in joined {
            all.names.extend(group.names);
            all.lines += group.lines;
            for (name, readers) in group.read {
                all.read.entry(name).or_default().extend(readers);
            }
        }
        groups.push(all);
    };
    for (name, (lines, used)) in items {
        let mut names: BTreeSet<String> = used
            .into_iter()
            .filter(|name| known.contains(name))
            .collect();
        names.insert(name);
        join(
            &mut groups,
            Group {
                names,
                read: BTreeMap::new(),
                lines,
            },
        );
    }
    // Those that need it through another crate too, which can pass its exports on.
    for reader in workspace.dependents(&of.name).into_iter().skip(1) {
        let read: BTreeSet<String> = public
            .iter()
            .filter(|name| {
                reader
                    .library
                    .iter()
                    .any(|source| source.names.contains(*name))
            })
            .cloned()
            .collect();
        let readers = BTreeSet::from([reader.name.clone()]);
        let group = |names: BTreeSet<String>| Group {
            read: names
                .iter()
                .map(|name| (name.clone(), readers.clone()))
                .collect(),
            names,
            lines: 0,
        };
        if COMPOSERS.contains(&reader.name.as_str()) {
            for name in read {
                join(&mut groups, group(BTreeSet::from([name])));
            }
        } else if !read.is_empty() {
            join(&mut groups, group(read));
        }
    }
    groups.retain(|group| !group.read.is_empty());
    groups.sort_by_key(|group| std::cmp::Reverse(group.lines));
    groups
}

fn collect(
    items: &[Item],
    into: &mut BTreeMap<String, (usize, HashSet<String>)>,
    public: &mut BTreeSet<String>,
) {
    for item in items {
        let name = match item {
            Item::Mod(module) => {
                if let Some((_, inside)) = &module.content {
                    collect(inside, into, public);
                }
                continue;
            }
            Item::Impl(item) => {
                let mut names = Vec::new();
                if let syn::Type::Path(path) = &*item.self_ty {
                    names.extend(
                        path.path.segments.last().map(|last| last.ident.to_string()),
                    );
                }
                names.pop()
            }
            Item::Macro(item) => item.ident.as_ref().map(ToString::to_string),
            _ => parts(item).map(|(visibility, name, _)| {
                if matches!(visibility, Visibility::Public(_)) {
                    public.insert(name.clone());
                }
                name
            }),
        };
        let Some(name) = name else { continue };
        let span = item.span();
        let (lines, used) = into.entry(name).or_default();
        *lines += span.end().line - span.start().line + 1;
        names_in(item.to_token_stream(), used);
    }
}

pub(crate) fn report(workspace: &Workspace, only: Option<&str>) -> Result<bool> {
    if let Some(name) = only {
        workspace
            .crates
            .get(name)
            .with_context(|| format!("no crate {name}"))?;
    }
    println!(
        "Skupiny exportů, které spolu nic nespojuje: nečte je společně žádný crate (kromě {}, \
         které aplikaci skládají) a navzájem se nepoužívají.",
        COMPOSERS.join(" a ")
    );
    let mut any = false;
    for of in workspace.crates.values() {
        if only.is_some_and(|only| only != of.name) {
            continue;
        }
        let groups = groups(workspace, of);
        if groups.len() < 2 && only.is_none() {
            continue;
        }
        any = true;
        println!("\n{} ({} řádků)", of.name, of.lines());
        for (at, group) in groups.iter().enumerate() {
            let readers: BTreeSet<&str> =
                group.read.values().flatten().map(String::as_str).collect();
            let advice = match (at, readers.len()) {
                (0, _) => "jádro crate".to_string(),
                (_, 1) => format!("přesunout do {}", readers.first().unwrap_or(&"")),
                _ if readers.iter().all(|reader| COMPOSERS.contains(reader)) => {
                    "čtou jen skládající crates, může zůstat".to_string()
                }
                _ => "vlastní crate".to_string(),
            };
            let mut names: Vec<&str> =
                group.read.keys().map(String::as_str).collect();
            let more = names.len().saturating_sub(6);
            names.truncate(6);
            let more = if more > 0 {
                format!(" a {more} dalších")
            } else {
                String::new()
            };
            println!(
                "  {:>5} řádků  {advice}: {}{more}",
                group.lines,
                names.join(", ")
            );
            println!(
                "               čte {}",
                readers.into_iter().collect::<Vec<_>>().join(", ")
            );
        }
    }
    if !any {
        println!("\nžádné");
    }
    Ok(true)
}
