//! The pages of the world, by real templates. Unlike in the application, each workspace and each project
//! has templates of its own, so that its pages can be made of the files that it has.
//!
//! There is no database: [`Records`] answers only `select <columns> from <kind>`, where a column can be
//! `count(*)` or have a name by `as [Name]`. What follows is not read, the rows are always those of the
//! workspace or the project.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::channel::mpsc::UnboundedReceiver;
use page::{
    Answers, Changed, Content, Error, Library, News, Page, Scope, Source, Templates,
};
use record::{Cell, Rows};

/// A page: its path without the end of the file, such as `Guides/Unit Tests`, and its template.
pub(crate) struct MockPage {
    path: String,
    /// `None` is a page that cannot be read on purpose.
    text: Option<String>,
}

pub(crate) fn page(path: &str, text: &str) -> MockPage {
    MockPage {
        path: path.to_string(),
        text: Some(text.to_string()),
    }
}

/// A real page in Markdown, it has its title in the text already.
pub(crate) fn real_page(path: &str, text: &str) -> MockPage {
    let text = match text.split_once('\n') {
        Some((title, rest)) if title.starts_with("# ") => rest.trim_start(),
        _ => text,
    };
    page(path, &template_of(text))
}

pub(crate) fn broken_page(path: &str) -> MockPage {
    MockPage {
        path: path.to_string(),
        text: None,
    }
}

/// Markdown as a template: what would begin a component or a script is only text, but for code, where
/// it means nothing.
fn template_of(markdown: &str) -> String {
    let mut template = String::with_capacity(markdown.len());
    let mut fence = None;
    for line in markdown.split_inclusive('\n') {
        let start = line.trim_start();
        let is_fence = start.starts_with("```") || start.starts_with("~~~");
        if is_fence {
            let marks = &start[..3];
            match fence {
                None => fence = Some(marks),
                Some(open) if open == marks => fence = None,
                Some(_) => {}
            }
        }
        if is_fence || fence.is_some() {
            template.push_str(line);
            continue;
        }
        // Every second part is between two marks of code.
        for (index, part) in line.split('`').enumerate() {
            if index > 0 {
                template.push('`');
            }
            match index % 2 {
                0 => {
                    template.push_str(&part.replace('<', "\\<").replace('{', "\\{"));
                }
                _ => template.push_str(part),
            }
        }
    }
    template
}

fn id_of(path: &str) -> String {
    format!("{}.mdx", path.to_lowercase().replace(' ', "-"))
}

fn templates(pages: Vec<MockPage>) -> Templates {
    let mut templates = Templates::default();
    for (index, page) in pages.into_iter().enumerate() {
        let id = id_of(&page.path);
        let title = page.path.rsplit('/').next().unwrap_or(&page.path);
        // They are in the order in which they are written down.
        let source = page
            .text
            .map(|text| {
                format!("---\ntitle: {title}\norder: {index}\n---\n\n{text}")
            })
            .ok_or_else(|| unreadable(&id));
        templates.insert(&id, source);
    }
    templates
}

fn unreadable(id: &str) -> Error {
    let why = "stream did not contain valid UTF-8";
    let source = std::io::Error::new(std::io::ErrorKind::InvalidData, why);
    Error::PageNotRead {
        id: id.to_string(),
        source: Arc::new(source),
    }
}

type Tables = HashMap<(Scope, String), Rows>;

fn lock(tables: &Mutex<Tables>) -> MutexGuard<'_, Tables> {
    tables.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The pages of the whole world.
#[derive(Default)]
pub(crate) struct Pages {
    libraries: Mutex<HashMap<Scope, Arc<Library>>>,
    /// The records by whose they are and by their kind.
    tables: Arc<Mutex<Tables>>,
    changed: events::Sender<News>,
}

impl Pages {
    fn library(&self, scope: &Scope) -> Result<Arc<Library>, Error> {
        let libraries = self
            .libraries
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let library = libraries.get(scope).cloned();
        library.ok_or(Error::NoWorkspace)
    }

    pub fn set(&self, scope: Scope, pages: Vec<MockPage>) {
        let tables = self.tables.clone();
        let library = Library::new(templates(pages), move |scope| {
            Ok(Box::new(Records {
                scope: scope.clone(),
                tables: lock(&tables).clone(),
                read: BTreeSet::new(),
            }) as Box<dyn Answers>)
        });
        let mut libraries = self
            .libraries
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        libraries.insert(scope, Arc::new(library));
    }

    /// For who does not follow it.
    pub fn page(&self, scope: &Scope, id: &str) -> Result<Content, Error> {
        self.library(scope)?.page(scope, id)
    }

    /// Tells of it as the application does.
    pub fn write_template(
        &self,
        scope: &Scope,
        id: &str,
        source: Option<&str>,
    ) -> Result<(), Error> {
        let library = self.library(scope)?;
        let mut templates = library.templates();
        match source {
            Some(source) => templates.insert(id, Ok(source.to_string())),
            None => templates.remove(id),
        }
        self.tell(library.set_templates(templates));
        Ok(())
    }

    pub(crate) fn write_rows(
        &self,
        scope: &Scope,
        kind: &str,
        rows: Rows,
    ) -> Result<(), Error> {
        let library = self.library(scope)?;
        lock(&self.tables).insert((scope.clone(), kind.to_string()), rows);
        let views = [kind.to_string()].into();
        self.tell(library.views_changed(&views, |of| of == scope));
        Ok(())
    }

    fn tell(&self, changed: Changed) {
        for (scope, id) in changed.pages {
            self.changed.send(&News::Page { scope, id });
        }
        if changed.has_list {
            self.changed.send(&News::List { workspace: None });
        }
    }
}

impl Source for Pages {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.changed.subscribe()
    }

    fn folder(&self, scope: &Scope, folder: &str) -> Result<Vec<Page>, Error> {
        self.library(scope)?.folder(scope, folder)
    }

    fn search(&self, scope: &Scope, query: &str) -> Result<Vec<Page>, Error> {
        self.library(scope)?.search(scope, query)
    }

    fn follow(&self, scope: &Scope, id: &str) -> Result<Content, Error> {
        self.library(scope)?.follow(scope, id)
    }
}

/// The records as they were when the page was opened.
struct Records {
    scope: Scope,
    tables: Tables,
    read: BTreeSet<String>,
}

impl Answers for Records {
    fn rows(&mut self, sql: &str, limit: usize) -> Result<Rows, String> {
        let words = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        let (columns, kind) = words
            .strip_prefix("select ")
            .and_then(|it| it.split_once(" from "))
            .ok_or("the world knows only select <columns> from <kind>")?;
        let kind = kind.split(' ').next().unwrap_or_default();
        let known = self.tables.keys().any(|(_, it)| it == kind);
        if !known {
            return Err(format!("no such table: {kind}"));
        }
        self.read.insert(kind.to_string());
        let nothing = Rows::default();
        let key = (self.scope.clone(), kind.to_string());
        let table = self.tables.get(&key).unwrap_or(&nothing);
        if columns.starts_with("count(*)") {
            let count = i64::try_from(table.rows.len()).unwrap_or(i64::MAX);
            return Ok(Rows {
                columns: vec!["count(*)".to_string()],
                rows: vec![vec![Cell::Integer(count)]],
                has_more: false,
            });
        }
        let (mut names, mut places) = (Vec::new(), Vec::new());
        for column in columns.split(", ") {
            let (column, name) =
                column.split_once(" as ").unwrap_or((column, column));
            let place = table.columns.iter().position(|it| it == column);
            if place.is_none() && !table.columns.is_empty() {
                return Err(format!("no such column: {column}"));
            }
            names.push(name.trim_matches(['[', ']']).to_string());
            places.extend(place);
        }
        let cells = |row: &Vec<Cell>| -> Vec<Cell> {
            places.iter().map(|it| row[*it].clone()).collect()
        };
        Ok(Rows {
            columns: names,
            rows: table.rows.iter().take(limit).map(cells).collect(),
            has_more: table.rows.len() > limit,
        })
    }

    fn has_rows(&mut self, sql: &str, is_value: bool) -> Result<bool, String> {
        let read = self.rows(sql, 1)?;
        let first = read.rows.first().and_then(|row| row.first());
        Ok(first.is_some_and(|it| !is_value || *it != Cell::Null))
    }

    fn read_views(&self) -> BTreeSet<String> {
        self.read.clone()
    }
}

#[cfg(test)]
mod tests {
    use page::Block;
    use workspace::WorkspaceId;

    use super::*;

    fn world(pages: Vec<MockPage>) -> (Pages, Scope) {
        let world = Pages::default();
        let scope = Scope::Workspace(WorkspaceId::new("a"));
        world.set(scope.clone(), pages);
        (world, scope)
    }

    #[test]
    fn folders_follow_from_the_paths() {
        let (world, scope) = world(vec![
            page("Introduction", "Hi."),
            page("Guides/Testing/Unit Tests", "Fast."),
            page("Guides/Installation", "Easy."),
            broken_page("Guides/Rollback"),
        ]);
        let ids = |folder| -> Vec<_> {
            let listing = world.folder(&scope, folder).unwrap();
            let pages = listing.into_iter();
            pages.map(|page| (page.id, page.is_folder)).collect()
        };
        assert_eq!(
            ids(""),
            [("introduction.mdx".into(), false), ("guides".into(), true)]
        );
        assert_eq!(
            ids("guides"),
            [
                ("guides/testing".into(), true),
                ("guides/installation.mdx".into(), false),
                ("guides/rollback.mdx".into(), false)
            ]
        );
        assert!(world.folder(&scope, "nowhere").is_err());
        assert_eq!(world.search(&scope, "tests UNIT").unwrap().len(), 1);
        let easy = world.follow(&scope, "guides/installation.mdx").unwrap();
        assert_eq!(easy.title, "Installation");
        assert_eq!(easy.blocks, [Block::Text("Easy.".into())]);
        let broken = world.follow(&scope, "guides/rollback.mdx").unwrap_err();
        assert_eq!(loadable::causes(&broken).len(), 1);
    }

    #[test]
    fn markdown_stays_what_it_was() {
        let text =
            "# T\n\nA <b> and `<c> {d}` {e}\n\n```rust\nif a < b {\n```\n<f>\n";
        let (world, scope) = world(vec![real_page("T", text)]);
        let page = world.follow(&scope, "t.mdx").unwrap();
        let expected =
            "A \\<b> and `<c> {d}` \\{e}\n\n```rust\nif a < b {\n```\n\n\\<f>";
        assert_eq!(page.blocks, [Block::Text(expected.into())]);
    }
}
