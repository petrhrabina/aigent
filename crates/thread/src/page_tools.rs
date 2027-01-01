//! The tools by which Claude reads the pages. Each call reads them anew, those of the workspace and of all its
//! projects that are not put away at that time. They only read, so nobody is asked before them.

use std::error::Error;
use std::sync::Arc;

use claude_agent::Tool;
use page::{LocalPages, Page, Scope, Source as _};
use project::ProjectId;
use schemars::JsonSchema;
use serde::Deserialize;
use workspace::WorkspaceId;

/// The pages of projects have this before their names, and then the name of the project: see [`folder_of`]. No
/// page of a workspace begins so, on the disk that folder has the templates of projects.
const OF_PROJECTS: &str = "projects/";

/// How many letters a tool answers with at most, about ten thousand tokens. Claude Code itself cuts an
/// answer of 25 thousand.
const LETTERS: usize = 30_000;
/// How many pages of the workspace are in a list, and how many of all its projects together.
const LISTED: usize = 200;
/// How many pages are in the answer to a search.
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
    /// With their names, those that are not put away.
    pub projects: Vec<(ProjectId, String)>,
}

#[derive(Deserialize, JsonSchema)]
struct ListInput {}

#[derive(Deserialize, JsonSchema)]
struct ReadInput {
    /// The name of the page from `list_pages` or `search_pages`, such as `testing.mdx`, or
    /// `projects/Invoice export/project.mdx` for a page of the project Invoice export.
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
            "Lists the pages of documentation about this workspace and about each of its projects. A page \
             of a project is named `projects/<project>/<page>.mdx`; in the name of the project `/`, `%` and \
             a few other characters are written as `%2F`, so use it as it is listed. Pages are made of \
             current data, so they are always up to date.",
            answering(pages, &reader, list),
        ),
        Tool::new(
            READ,
            "Reads one page of documentation of the workspace or of a project as Markdown, or only one \
             section of it.",
            answering(pages, &reader, read),
        ),
        Tool::new(
            SEARCH,
            "Finds pages of documentation by words in their titles and text, with the lines that have \
             them. It searches the workspace and all its projects.",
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

/// The name of a project as one folder in the name of a page. What would end the folder or the quotes around it
/// is written as in an address, and so is `%`, so that two projects never have the same one. Letters outside of
/// ASCII stay as they are, for Claude to read them.
fn folder_of(project: &str) -> String {
    let mut folder = String::new();
    for (at, letter) in project.char_indices() {
        let is_hidden = at == 0 && letter == '.';
        if is_hidden || matches!(letter, '/' | '%' | '`') || letter.is_control() {
            let mut bytes = [0; 4];
            let bytes = letter.encode_utf8(&mut bytes).bytes();
            folder.extend(bytes.map(percent_encoding::percent_encode_byte));
        } else {
            folder.push(letter);
        }
    }
    folder
}

impl Reader {
    /// Of this name of a page whose it is, and the id it has there.
    fn find(&self, name: &str) -> Result<(Scope, String), String> {
        let Some(inner) = name.strip_prefix(OF_PROJECTS) else {
            let workspace = Scope::Workspace(self.workspace.clone());
            return Ok((workspace, name.to_string()));
        };
        let (folder, id) = inner.split_once('/').unwrap_or((inner, ""));
        let wanted = percent_encoding::percent_decode_str(folder);
        let wanted = wanted.decode_utf8_lossy();
        let projects = self.projects.iter();
        let same = projects.clone().find(|(_, it)| *it == wanted);
        // No two names differ only in the case of letters of ASCII.
        let similar = || {
            let mut projects = projects;
            projects.find(|(_, it)| it.eq_ignore_ascii_case(&wanted))
        };
        let (project, _) = same.or_else(similar).ok_or_else(|| {
            format!("There is no project {wanted}, {LIST} says which there are")
        })?;
        Ok((Scope::Project(project.clone()), id.to_string()))
    }

    fn projects(&self) -> impl Iterator<Item = (&str, Scope)> {
        let projects = self.projects.iter();
        projects.map(|(id, name)| (name.as_str(), Scope::Project(id.clone())))
    }
}

/// How many of each group are taken, `most` of all together. Each gets as much as the others, and what a small
/// one does not need is for the rest.
fn shares(counts: &[usize], most: usize) -> Vec<usize> {
    let mut shares = vec![0; counts.len()];
    let mut left = most;
    loop {
        let wanting = shares.iter().zip(counts).filter(|(it, count)| it < count);
        let wanting = wanting.count();
        if wanting == 0 || left == 0 {
            return shares;
        }
        // The rest that is less than one for each is for the first ones.
        let each = (left / wanting).max(1);
        for (share, count) in shares.iter_mut().zip(counts) {
            let more = each.min(count - *share).min(left);
            *share += more;
            left -= more;
        }
    }
}

fn list(
    pages: &LocalPages,
    reader: &Reader,
    _: &ListInput,
) -> Result<String, String> {
    let of_workspace = pages.search(&Scope::Workspace(reader.workspace.clone()), "");
    let of_workspace = of_workspace.map_err(|error| in_words(&error))?;
    let mut written = vec!["# Workspace\n".to_string()];
    write_list(&mut written, "", &of_workspace, LISTED);

    let listed = |(name, scope): (&str, Scope)| {
        // The others can be read all the same.
        let listed = pages.search(&scope, "").map_err(|error| in_words(&error));
        (name.to_string(), listed)
    };
    let projects: Vec<_> = reader.projects().map(listed).collect();
    let counts = projects.iter();
    let counts: Vec<_> = counts
        .map(|(_, listed)| listed.as_ref().map_or(0, Vec::len))
        .collect();
    let shares = shares(&counts, LISTED);
    // Without this their headings alone could be longer than all else.
    let hidden = projects.len().saturating_sub(LISTED);
    for ((name, listed), share) in projects.iter().zip(shares).take(LISTED) {
        written.push(format!("\n# Project {name}\n"));
        match listed {
            Ok(listed) => {
                let prefix = format!("{OF_PROJECTS}{}/", folder_of(name));
                write_list(&mut written, &prefix, listed, share);
            }
            Err(why) => written.push(format!("_The pages cannot be read: {why}_")),
        }
    }
    if hidden > 0 {
        written.push(format!(
            "\n_There are {hidden} more projects, {SEARCH} finds their pages._"
        ));
    }
    Ok(written.join("\n").trim_end().to_string())
}

/// The first `most` pages, and how many there are when that is not all.
fn write_list(written: &mut Vec<String>, prefix: &str, pages: &[Page], most: usize) {
    let count = pages.len();
    if count == 0 {
        written.push("_No pages_".to_string());
    }
    let line = |page: &Page| format!("- `{prefix}{}` {}", page.id, page.title);
    written.extend(pages.iter().take(most).map(line));
    if count > most {
        written.push(format!(
            "\n_These are the first {most} of {count} pages, {SEARCH} finds the others._"
        ));
    }
}

fn read(
    pages: &LocalPages,
    reader: &Reader,
    input: &ReadInput,
) -> Result<String, String> {
    let name = input.page.trim();
    let (scope, id) = reader.find(name)?;
    let content = pages.page(&scope, &id);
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
    let workspace = Scope::Workspace(reader.workspace.clone());
    let listed = pages.search(&workspace, "");
    let listed = listed.map_err(|error| in_words(&error))?;
    let of_workspace = found_in(pages, &workspace, "", listed, &words);
    let of_project = |(name, scope): (&str, Scope)| match pages.search(&scope, "") {
        Ok(listed) => {
            let prefix = format!("{OF_PROJECTS}{}/", folder_of(name));
            found_in(pages, &scope, &prefix, listed, &words)
        }
        // Another project can have what is looked for.
        Err(error) => {
            tracing::debug!(%error, "the pages of a project were not searched");
            Vec::new()
        }
    };
    let of_projects: Vec<_> = reader.projects().map(of_project).collect();

    // Neither the workspace nor one large project pushes the others out.
    let counts: Vec<_> = of_projects.iter().map(Vec::len).collect();
    let all = [of_workspace.len(), counts.iter().sum()];
    let count = all.iter().sum::<usize>();
    let halves = shares(&all, FOUND);
    let groups = [(of_workspace, halves[0])].into_iter();
    let groups =
        groups.chain(of_projects.into_iter().zip(shares(&counts, halves[1])));
    let mut found: Vec<_> = groups
        .flat_map(|(found, share)| found.into_iter().take(share))
        .collect();
    if count == 0 {
        return Ok("No page has these words.".to_string());
    }
    if count > FOUND {
        found.push(format!(
            "\n_These are {FOUND} of {count} pages, more words would find fewer._"
        ));
    }
    Ok(found.join("\n"))
}

/// The pages that have all the words, each with the lines where some of them are.
fn found_in(
    pages: &LocalPages,
    scope: &Scope,
    prefix: &str,
    listed: Vec<Page>,
    words: &[&str],
) -> Vec<String> {
    let found = listed.into_iter().filter_map(|page| {
        let text = match pages.page(scope, &page.id) {
            Ok(content) => page::markdown(&content),
            // Another page can be the one that is looked for.
            Err(error) => {
                tracing::debug!(%error, "a page was not searched");
                return None;
            }
        };
        let lowercase = text.to_lowercase();
        if !words.iter().all(|word| lowercase.contains(word)) {
            return None;
        }
        let has_word = |line: &&str| {
            let line = line.to_lowercase();
            words.iter().any(|word| line.contains(word))
        };
        let lines = text.lines().skip(1).filter(has_word).take(FOUND_LINES);
        let lines = lines.map(|it| format!("  > {}", cut(it.trim())));
        let name = format!("- `{prefix}{}` {}", page.id, page.title);
        let all: Vec<_> = [name].into_iter().chain(lines).collect();
        Some(all.join("\n"))
    });
    found.collect()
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
    fn a_name_of_a_page_leads_to_one_project() {
        let names = [
            "Invoice export",
            "projects",
            "guides",
            "guides/a",
            "guides%2Fa",
            "Faktury č. 5",
            "..",
            "`a`\nb",
            "100 %",
            "Ž",
            "ž",
        ];
        let id = |name: &str| ProjectId::new(format!("of {name}"));
        let reader = Reader {
            workspace: WorkspaceId::new("w"),
            projects: names.map(|it| (id(it), it.to_string())).to_vec(),
        };
        let mut folders = std::collections::HashSet::new();
        for name in names {
            let folder = folder_of(name);
            assert!(!folder.contains(['/', '`', '\n']), "{folder}");
            let page = format!("{OF_PROJECTS}{folder}/a/b.mdx");
            let (scope, page) = reader.find(&page).unwrap();
            assert_eq!(scope, Scope::Project(id(name)));
            assert_eq!(page, "a/b.mdx");
            assert!(folders.insert(folder), "{name}");
        }
        assert_eq!(folder_of("Faktury č. 5/b"), "Faktury č. 5%2Fb");
        let of = |name: &str| reader.find(name).map(|(scope, _)| scope);
        let export = Ok(Scope::Project(id("Invoice export")));
        assert_eq!(of("projects/invoice EXPORT/a.mdx"), export);
        assert_eq!(of("projects/Invoice%20export/a.mdx"), export);
        let workspace = Ok(Scope::Workspace(WorkspaceId::new("w")));
        assert_eq!(of("guides/a.mdx"), workspace);
        for unknown in ["projects/a.mdx", "projects/nobody/a.mdx"] {
            assert!(of(unknown).unwrap_err().contains("no project"));
        }
    }

    #[test]
    fn many_pages_of_one_leave_a_place_for_the_others() {
        assert_eq!(shares(&[], 5), [] as [usize; 0]);
        assert_eq!(shares(&[1, 2], 5), [1, 2]);
        assert_eq!(shares(&[100, 1, 100], 11), [5, 1, 5]);
        assert_eq!(shares(&[3, 3, 3], 2), [1, 1, 0]);
        assert_eq!(shares(&[1, 500], 20), [1, 19]);
        assert_eq!(shares(&[500, 500], 20), [10, 10]);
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
