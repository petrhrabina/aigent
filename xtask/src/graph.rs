//! Reachability over names.

use std::collections::{BTreeMap, BTreeSet};

pub(crate) type Links<T> = BTreeMap<String, BTreeMap<String, T>>;

/// `from` and all that is reached from it over `next`.
pub(crate) fn reached<'a, I: Iterator<Item = &'a String>>(
    from: &'a String,
    next: impl Fn(&'a String) -> I,
) -> BTreeSet<&'a String> {
    let mut found = BTreeSet::from([from]);
    let mut open = vec![from];
    while let Some(at) = open.pop() {
        for to in next(at) {
            if found.insert(to) {
                open.push(to);
            }
        }
    }
    found
}

/// The groups of more than one name that all reach each other, the largest first.
pub(crate) fn cycles<T>(links: &Links<T>) -> Vec<BTreeSet<&String>> {
    let forward: BTreeMap<_, _> = links
        .keys()
        .map(|name| (name, reached(name, |at| links[at].keys())))
        .collect();
    let mut placed = BTreeSet::new();
    let mut found = Vec::new();
    for name in links.keys() {
        if placed.contains(name) {
            continue;
        }
        let group: BTreeSet<_> = forward[name]
            .iter()
            .copied()
            .filter(|other| forward[other].contains(name))
            .collect();
        placed.extend(group.iter().copied());
        if group.len() > 1 {
            found.push(group);
        }
    }
    found.sort_by_key(|group| std::cmp::Reverse(group.len()));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cycle_is_what_reaches_itself() {
        let mut links: Links<()> = BTreeMap::new();
        for (from, to) in [("a", "b"), ("b", "a"), ("b", "c"), ("d", "a")] {
            links.entry(to.into()).or_default();
            links.entry(from.into()).or_default().insert(to.into(), ());
        }
        let found = cycles(&links);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0]
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }
}
