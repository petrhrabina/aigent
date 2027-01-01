//! The tools by which Claude reads the pages. Each call reads them anew, for the workspace and the project
//! that the thread is in at that time. They only read, so nobody is asked before them.

use std::error::Error;
use std::sync::Arc;

use claude_agent::Tool;
use page::{LocalPages, Page, Scope, Source as _};
use project::ProjectId;
use schemars::JsonSchema;
use serde::Deserialize;
use workspace::WorkspaceId;

/// The pages of a project have this before their names, as on the disk.
const OF_PROJECT: &str = "projects/";

/// How many letters a tool answers with at most, about ten thousand tokens. Claude Code itself cuts an
/// answer of 25 thousand.
const LETTERS: usize = 30_000;
/// How many pages are in a list, and how many in the answer to a search.
const LISTED: usize = 200;
const FOUND: usize = 20;
/// How many lines of a page that was found are in the answer, and how much of each.
const FOUND_LINES: usize = 3;
const FOUND_LETTERS: usize = 200;

const LIST: &str = "list_pages";
const READ: &str = "read_page";
const SEARCH: &str = "search_pages";

/// For whom the pages are read.
pub(crate) struct Reader {
    pub workspace: WorkspaceId,
    pub project: Option<ProjectId>,
}

#[derive(Deserialize, JsonSchema)]
struct ListInput {}

#[derive(Deserialize, JsonSchema)]
struct ReadInput {
    /// The name of the page from `list_pages` or `search_pages`, such as `testing.mdx`.
    page: String,
    /// The heading of a section, to read only that one.
    section: Option<String>,
    /// The line to begin at, from 1. For the rest of a long page.
    from_line: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct SearchInput {
    /// The words to look for. Those pages are found that have all of them, in any order and case.
    query: String,
}

/// The names under which Claude calls the tools. Only these need no permission: a pattern for the whole
/// server would let through whatever is added to it.
pub(crate) fn names() -> Vec<String> {
    [LIST, READ, SEARCH]
        .map(|name| format!("mcp__host__{name}"))
        .to_vec()
}

pub(crate) fn tools(
    pages: &Arc<LocalPages>,
    reader: impl Fn() -> Result<Reader, crate::Error> + Clone + Send + Sync + 'static,
) -> Vec<Tool> {
    vec![
        Tool::new(
            LIST,
            "Lists the pages of documentation about this workspace, and about the project of this \
             conversation if it has one. Pages are made of current data, so they are always up to date.",
            answering(pages, &reader, list),
        ),
        Tool::new(
            READ,
            "Reads one page of documentation as Markdown, or only one section of it.",
            answering(pages, &reader, read),
        ),
        Tool::new(
            SEARCH,
            "Finds pages of documentation by words in their titles and text, with the lines that have \
             them.",
            answering(pages, &reader, search),
        ),
    ]
}

/// What a tool does: `answer` with the pages of whoever asks. The session must not keep the pages when
/// nobody else has them.
fn answering<Input: 'static, Whose>(
    pages: &Arc<LocalPages>,
    reader: &Whose,
    answer: fn(&LocalPages, &Reader, &Input) -> Result<String, String>,
) -> impl Fn(Input) -> Result<String, String> + use<Input, Whose>
where
    Whose: Fn() -> Result<Reader, crate::Error> + Clone + Send + Sync + 'static,
{
    let (pages, reader) = (Arc::downgrade(pages), reader.clone());
    move |input| {
        let pages = pages.upgrade().ok_or("Aigent is closing")?;
        let reader = reader().map_err(|error| in_words(&error))?;
        answer(&pages, &reader, &input)
    }
}

/// An error for Claude, which has no journal: with its causes.
fn in_words(error: &dyn Error) -> String {
    let parts = [error.to_string()]
        .into_iter()
        .chain(loadable::causes(error));
    parts.collect::<Vec<_>>().join(": ")
}

impl Reader {
    /// The workspace first, with what is before the names of the pages.
    fn scopes(&self) -> Vec<(Scope, &'static str)> {
        let workspace = Scope::Workspace(self.workspace.clone());
        let project = self.project.clone().map(Scope::Project);
        let project = project.map(|it| (it, OF_PROJECT));
        [(workspace, "")].into_iter().chain(project).collect()
    }
}

fn list(
    pages: &LocalPages,
    reader: &Reader,
    _: &ListInput,
) -> Result<String, String> {
    let mut written = Vec::new();
    for (scope, prefix) in reader.scopes() {
        let title = match &scope {
            Scope::Workspace(_) => "Workspace".to_string(),
            Scope::Project(project) => {
                let name = pages.project_name(project);
                format!("Project {}", name.map_err(|error| in_words(&error))?)
            }
        };
        written.push(format!("# {title}\n"));
        let listed = pages.search(&scope, "");
        let listed = listed.map_err(|error| in_words(&error))?;
        if listed.is_empty() {
            written.push("_No pages_".to_string());
        }
        let count = listed.len();
        let line = |page: Page| format!("- `{prefix}{}` {}", page.id, page.title);
        written.extend(listed.into_iter().take(LISTED).map(line));
        if count > LISTED {
            written.push(format!(
                "\n_These are the first {LISTED} of {count} pages, {SEARCH} finds the others._"
            ));
        }
        written.push(String::new());
    }
    Ok(written.join("\n").trim_end().to_string())
}

fn read(
    pages: &LocalPages,
    reader: &Reader,
    input: &ReadInput,
) -> Result<String, String> {
    let name = input.page.trim();
    let of_project = reader.project.clone().zip(name.strip_prefix(OF_PROJECT));
    let (scope, id) = match of_project {
        Some((project, id)) => (Scope::Project(project), id),
        None => (Scope::Workspace(reader.workspace.clone()), name),
    };
    let content = pages.page(&scope, id);
    let content = content.map_err(|error| in_words(&error))?;
    let mut text = page::markdown(&content);
    if content.blocks.is_empty() {
        text += "\n_There is nothing to show yet._\n";
    }
    if let Some(section) = &input.section {
        text = section_of(&text, section).ok_or_else(|| {
            let known = headings(&text).map(|it| it.title).collect::<Vec<_>>();
            format!(
                "The page {name} has no section {section}. It has: {}",
                known.join(", ")
            )
        })?;
    }
    Ok(part_of(&text, input.from_line.unwrap_or(1).max(1)))
}

fn search(
    pages: &LocalPages,
    reader: &Reader,
    input: &SearchInput,
) -> Result<String, String> {
    let query = input.query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    if words.is_empty() {
        return Err("The query has no words".to_string());
    }
    let mut found = Vec::new();
    let mut count = 0;
    for (scope, prefix) in reader.scopes() {
        let listed = pages.search(&scope, "");
        for page in listed.map_err(|error| in_words(&error))? {
            let text = match pages.page(&scope, &page.id) {
                Ok(content) => page::markdown(&content),
                // Another page can be the one that is looked for.
                Err(error) => {
                    tracing::debug!(%error, "a page was not searched");
                    continue;
                }
            };
            let lowercase = text.to_lowercase();
            if !words.iter().all(|word| lowercase.contains(word)) {
                continue;
            }
            count += 1;
            if count > FOUND {
                continue;
            }
            found.push(format!("- `{prefix}{}` {}", page.id, page.title));
            let has_word = |line: &&str| {
                let line = line.to_lowercase();
                words.iter().any(|word| line.contains(word))
            };
            let lines = text.lines().skip(1).filter(has_word).take(FOUND_LINES);
            found.extend(lines.map(|it| format!("  > {}", cut(it.trim()))));
        }
    }
    if count == 0 {
        return Ok("No page has these words.".to_string());
    }
    if count > FOUND {
        found.push(format!(
            "\n_These are the first {FOUND} of {count} pages, more words would find fewer._"
        ));
    }
    Ok(found.join("\n"))
}

fn cut(line: &str) -> String {
    match line.char_indices().nth(FOUND_LETTERS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

/// The lines from the number `from` that fit into one answer, and where the rest is.
fn part_of(text: &str, from: usize) -> String {
    let lines: Vec<_> = text.lines().collect();
    let mut part = String::new();
    let mut letters = 0;
    let mut next = from;
    for line in lines.iter().skip(from - 1) {
        let length = line.chars().count() + 1;
        if letters + length > LETTERS {
            // A line that would fit into no answer is shortened, or nobody would get past it.
            if letters == 0 {
                part.extend(line.chars().take(LETTERS));
                part.push_str("…\n");
                next += 1;
            }
            break;
        }
        letters += length;
        part.push_str(line);
        part.push('\n');
        next += 1;
    }
    if from > lines.len() {
        return format!("_The text has only {} lines._", lines.len());
    }
    if next <= lines.len() {
        part = format!(
            "{part}\n_This is not all: lines {from} to {} of {}. Go on with from_line {next}, or read one \
             section._",
            next - 1,
            lines.len()
        );
    }
    part.trim_end().to_string()
}

struct Heading {
    level: usize,
    title: String,
    /// The index of its line.
    line: usize,
}

/// The headings of the text, but for what looks like one in code.
fn headings(text: &str) -> impl Iterator<Item = Heading> {
    let mut fence: Option<&str> = None;
    text.lines().enumerate().filter_map(move |(line, text)| {
        let trimmed = text.trim_start();
        let marks = trimmed.len() - trimmed.trim_start_matches(['`', '~']).len();
        if let Some(open) = fence {
            // It ends with at least as many of the same marks and nothing else.
            if trimmed.starts_with(open) && trimmed[marks..].trim().is_empty() {
                fence = None;
            }
            return None;
        }
        if marks >= 3 {
            fence = Some(&trimmed[..marks]);
            return None;
        }
        let level = text.len() - text.trim_start_matches('#').len();
        let title = text[level..].strip_prefix(' ')?;
        (1..=6).contains(&level).then(|| Heading {
            level,
            title: title.trim().replace('\\', ""),
            line,
        })
    })
}

/// The first section with this heading, up to the next one that is not inside of it.
fn section_of(text: &str, title: &str) -> Option<String> {
    let wanted = title
        .trim()
        .trim_start_matches('#')
        .trim()
        .replace('\\', "");
    let mut all = headings(text)
        .skip_while(|it| it.title.to_lowercase() != wanted.to_lowercase());
    let first = all.next()?;
    let end = all.find(|it| it.level <= first.level).map(|it| it.line);
    let lines = text.lines().skip(first.line);
    let lines = match end {
        Some(end) => lines.take(end - first.line).collect::<Vec<_>>(),
        None => lines.collect(),
    };
    Some(lines.join("\n").trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# Page\n\nText\n\n## A \\*b\\*\n\n1\n\n### In\n\n2\n\n```sh\n# no heading\n## C\n```\n\n## C\n\n3\n";

    #[test]
    fn a_section_has_what_is_inside_of_it() {
        let section = |title| section_of(TEXT, title);
        let titles: Vec<_> = headings(TEXT).map(|it| it.title).collect();
        assert_eq!(titles, ["Page", "A *b*", "In", "C"]);
        assert_eq!(section("## c").unwrap(), "## C\n\n3");
        assert_eq!(
            section("in").unwrap(),
            "### In\n\n2\n\n```sh\n# no heading\n## C\n```"
        );
        let outer = section(" a *B* ").unwrap();
        assert!(
            outer.starts_with("## A") && outer.contains("### In"),
            "{outer}"
        );
        assert!(!outer.contains('3'), "{outer}");
        assert_eq!(section("no heading"), None);
    }

    #[test]
    fn a_long_text_comes_by_parts_that_give_all_of_it() {
        let lines = (1..=5000).map(|it| format!("line {it}\n"));
        let text = lines.collect::<Vec<_>>().concat();
        let (mut from, mut all) = (1, Vec::new());
        loop {
            let part = part_of(&text, from);
            assert!(part.chars().count() < LETTERS + 200);
            let lines = part.lines().filter(|it| it.starts_with("line "));
            all.extend(lines.map(str::to_string));
            let Some((_, rest)) = part.split_once("Go on with from_line ") else {
                break;
            };
            from = rest.split(',').next().unwrap().parse().unwrap();
        }
        assert_eq!(all.join("\n") + "\n", text);
        assert_eq!(part_of("a\n", 5), "_The text has only 1 lines._");
        let long = "x".repeat(LETTERS + 5) + "\nafter";
        assert!(part_of(&long, 1).contains("from_line 2"));
        assert_eq!(part_of(&long, 2), "after");
        let longer = "x".repeat(LETTERS * 2);
        assert!(part_of(&longer, 1).chars().count() < LETTERS + 200);
    }

    #[test]
    fn only_the_three_tools_need_no_permission() {
        assert_eq!(
            names(),
            [
                "mcp__host__list_pages",
                "mcp__host__read_page",
                "mcp__host__search_pages"
            ]
        );
    }
}
