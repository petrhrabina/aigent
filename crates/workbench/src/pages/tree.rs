//! The routes of pages as a tree, and its rows.

use std::collections::HashSet;

use bridge::docs::PageInfo;
use indexmap::IndexMap;

/// A row of the tree: a page, or a part of routes that is no page itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Row {
    pub route: String,
    pub title: String,
    pub icon: Option<String>,
    pub level: usize,
    pub is_page: bool,
    /// Whether what is under it shows; `None` when nothing is.
    pub open: Option<bool>,
}

#[derive(Default)]
struct Node<'a> {
    page: Option<&'a PageInfo>,
    children: IndexMap<&'a str, Node<'a>>,
}

impl Node<'_> {
    /// Whether what is under it is made from a template, which can be hundreds of pages.
    fn is_made_from_template(&self) -> bool {
        self.children
            .values()
            .any(|child| child.page.is_some_and(|page| page.template.is_some()))
    }
}

/// The rows of `pages` that show, siblings in the order the bridge gives them. The routes in `toggled` are
/// opened or closed against what they are at first: open, but for those with pages made from a
/// template.
pub(crate) fn rows(pages: &[PageInfo], toggled: &HashSet<String>) -> Vec<Row> {
    let mut root = Node::default();
    for page in pages {
        let mut node = &mut root;
        for part in page.route.split('/').filter(|part| !part.is_empty()) {
            node = node.children.entry(part).or_default();
        }
        node.page = Some(page);
    }
    let mut rows = Vec::new();
    // The page of the project itself has no name to be a branch of.
    if let Some(page) = root.page {
        rows.push(row("/", "/", Some(page), 0, None));
    }
    add_children(&mut rows, &root, "", 0, toggled);
    rows
}

fn add_children(
    rows: &mut Vec<Row>,
    node: &Node,
    parent: &str,
    level: usize,
    toggled: &HashSet<String>,
) {
    for (name, child) in &node.children {
        let route = format!("{parent}/{name}");
        let open = (!child.children.is_empty())
            .then(|| child.is_made_from_template() == toggled.contains(&route));
        rows.push(row(&route, name, child.page, level, open));
        if open == Some(true) {
            add_children(rows, child, &route, level + 1, toggled);
        }
    }
}

fn row(
    route: &str,
    name: &str,
    page: Option<&PageInfo>,
    level: usize,
    open: Option<bool>,
) -> Row {
    Row {
        route: route.to_string(),
        title: page.map_or(name, |page| &page.title).to_string(),
        icon: page.and_then(|page| page.icon.clone()),
        level,
        is_page: page.is_some(),
        open,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use bridge::docs::PageInfo;

    use super::rows;

    fn page(route: &str, template: Option<&str>) -> PageInfo {
        PageInfo {
            route: route.to_string(),
            title: format!("Title of {route}"),
            description: None,
            icon: None,
            source: "/w/assets/docs/a.mdx".into(),
            template: template.map(str::to_string),
        }
    }

    /// The rows as text: the level, `+` or `-` for what is closed or open, the route.
    fn shown(pages: &[PageInfo], toggled: &[&str]) -> Vec<String> {
        let toggled: HashSet<String> =
            toggled.iter().map(|route| route.to_string()).collect();
        rows(pages, &toggled)
            .iter()
            .map(|row| {
                let sign = match row.open {
                    None => "",
                    Some(true) => "-",
                    Some(false) => "+",
                };
                format!("{}{sign}{}", row.level, row.route)
            })
            .collect()
    }

    #[test]
    fn routes_are_a_tree_and_pages_of_a_template_are_folded() {
        let pages = [
            page("/tasks/A-2", Some("/tasks/[key]")),
            page("/tasks/A-1", Some("/tasks/[key]")),
            page("/tasks", None),
            page("/server/ports", None),
        ];
        assert_eq!(
            shown(&pages, &[]),
            ["0+/tasks", "0-/server", "1/server/ports"]
        );
        assert_eq!(
            shown(&pages, &["/tasks", "/server"]),
            ["0-/tasks", "1/tasks/A-2", "1/tasks/A-1", "0+/server"]
        );
        let rows = rows(&pages, &HashSet::new());
        assert!(!rows[1].is_page);
        assert_eq!(rows[1].title, "server");
        assert_eq!(rows[0].title, "Title of /tasks");
    }

    #[test]
    fn the_page_of_the_root_comes_first() {
        assert_eq!(
            shown(&[page("/a", None), page("/", None)], &[]),
            ["0/", "0/a"]
        );
    }
}
