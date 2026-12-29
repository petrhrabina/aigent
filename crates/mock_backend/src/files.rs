//! The files of real projects as they were on 29 December 2026. Nothing is read from the disk at
//! run time: `data/*/files.txt` is a list of paths and `data/*/files` the contents of some of them.

use std::io;

use domain::{
    BackendError, ErrorKind, FileEntry, FileMatches, LineMatch, Listing, Result,
    SearchEnd, SearchQuery,
};
use regex::{Regex, RegexBuilder};

/// The files of one workspace.
pub struct Files {
    /// The paths from the main folder, one on a line.
    paths: &'static str,
    texts: &'static [(&'static str, &'static str)],
}

/// A file of the folder `data` and its path in the workspace. TS: `import text from "…?raw"`.
macro_rules! texts {
    ($workspace:literal: $($path:literal),* $(,)?) => {
        Files {
            paths: include_str!(concat!("../data/", $workspace, "/files.txt")),
            texts: &[$((
                $path,
                include_str!(concat!("../data/", $workspace, "/files/", $path)),
            )),*],
        }
    };
}

pub static AIGENT: Files = texts!("aigent":
    "README.md",
    "CLAUDE.md",
    "Taskfile.yml",
    "crates/keypress/src/key.rs",
    "crates/mermaid/src/theme.rs",
    "docs/agent-panel.md",
    "docs/building-from-source.md",
    "docs/crates.md",
    "docs/decisions.md",
    "docs/errors.md",
    "docs/markdown-preview.md",
    "docs/new-release.md",
    "docs/pages.md",
    "docs/projects.md",
    "docs/testing.md",
    "docs/workflows-panel.md",
);

pub(crate) static BUILDERS: Files = texts!("builders":
    "README.md",
    "Taskfile.yml",
    "docs/overview.md",
    "docs/harness.md",
    "docs/raycast.md",
);

pub(crate) static PHPILOT: Files =
    texts!("phpilot": "CLAUDE.md", "Taskfile.yml", "samples/README.md");

pub(crate) static ZED_FORK: Files = texts!("zed-fork":
    "Taskfile.yml",
    "docs/README.md",
    "docs/fork/claude-adapter.md",
    "docs/fork/fim-qwen.md",
    "docs/fork/input-toolbar.md",
    "docs/fork/large-diff-fold.md",
    "docs/fork/message-edit.md",
    "docs/fork/smooth-tail.md",
    "docs/fork/stable-build.md",
    "docs/fork/system-prompt-file.md",
    "docs/fork/test-support.md",
    "docs/fork/theme-tokens.md",
);

pub(crate) static GPUI: Files = texts!("gpui": "CLAUDE.md", "Taskfile.yml");

/// A folder that the user has added, the world knows no files of it.
pub(crate) static UNKNOWN: Files = Files {
    paths: "",
    texts: &[],
};

/// A file that cannot be read on purpose, each workspace has it.
const LOCKED: &str = "locked.txt";

/// Files that are no text.
const BINARY: [&str; 8] =
    ["png", "jpg", "ico", "icns", "ttf", "woff2", "wasm", "wav"];

impl Files {
    pub fn paths(&self) -> impl Iterator<Item = &'static str> {
        self.paths.lines().chain([LOCKED])
    }

    pub fn read_folder(&self, folder: &str) -> Listing<FileEntry> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut entries: Vec<FileEntry> = self
            .paths()
            .filter_map(|path| path.strip_prefix(&prefix))
            .map(|rest| {
                let (name, is_folder) = match rest.split_once('/') {
                    Some((name, _)) => (name, true),
                    None => (rest, false),
                };
                FileEntry {
                    path: format!("{prefix}{name}"),
                    name: name.to_string(),
                    is_folder,
                }
            })
            .collect();
        // `false` comes before `true`, so folders are first.
        entries.sort_by_key(|entry| (!entry.is_folder, entry.name.to_lowercase()));
        // A folder appeared as many times as it has files.
        entries.dedup();
        entries.into()
    }

    pub fn text(&self, path: &str) -> Result<String> {
        if path == LOCKED {
            return Err(BackendError::failed(
                format!("The file {path} cannot be read"),
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "permission denied (os error 13)",
                ),
            ));
        }
        if let Some((_, text)) = self.texts.iter().find(|(known, _)| *known == path)
        {
            return Ok(text.to_string());
        }
        if !self.paths().any(|known| known == path) {
            return Err(BackendError::not_found(format!("The file {path}")));
        }
        let extension = path.rsplit('.').next().unwrap_or_default();
        if BINARY.contains(&extension) {
            return Err(BackendError::new(
                ErrorKind::Refused,
                "This is not a text file.",
            ));
        }
        Ok(format!(
            "The mock data has only the name of {path}, not its text."
        ))
    }

    /// Searches in the files that have a text. The others have only a name in the mock.
    pub fn search_text(&self, query: &SearchQuery) -> (Vec<FileMatches>, SearchEnd) {
        let regex = match regex_of(query) {
            Ok(regex) => regex,
            Err(reason) => return (Vec::new(), SearchEnd::BadPattern(reason)),
        };
        let files = self.texts.iter().filter_map(|(path, text)| {
            let lines = find_in_text(text, &regex);
            (!lines.is_empty()).then(|| FileMatches {
                path: path.to_string(),
                lines,
            })
        });
        (files.collect(), SearchEnd::All)
    }

    /// The text of a file the mock knows whole. A missing one is a bug.
    pub fn known(&self, path: &str) -> &'static str {
        let known = self.texts.iter().find(|(known, _)| *known == path);
        known.unwrap_or_else(|| panic!("data has no {path}")).1
    }

    /// The text of a page of the documentation. The list of pages is in the code, a missing one is
    /// a bug.
    pub fn page(&self, path: &str) -> &'static str {
        without_front_matter(self.known(path))
    }
}

/// The error is why the expression of the query is wrong.
fn regex_of(query: &SearchQuery) -> std::result::Result<Regex, String> {
    let text = match query.is_regex {
        true => query.text.clone(),
        false => regex::escape(&query.text),
    };
    let text = match query.is_whole_word {
        true => format!(r"\b(?:{text})\b"),
        false => text,
    };
    let regex = RegexBuilder::new(&text)
        .case_insensitive(!query.is_case_sensitive)
        .build();
    regex.map_err(|error| {
        let error = error.to_string();
        let reason = error
            .lines()
            .rev()
            .find_map(|it| it.strip_prefix("error: "));
        reason.unwrap_or("it is not valid").to_string()
    })
}

fn find_in_text(text: &str, regex: &Regex) -> Vec<LineMatch> {
    let lines = text.lines().enumerate();
    let found = lines.filter_map(|(ix, line)| {
        let ranges = regex.find_iter(line).map(|it| it.range());
        let ranges: Vec<_> = ranges.filter(|it| !it.is_empty()).collect();
        (!ranges.is_empty()).then(|| LineMatch {
            line: ix + 1,
            cut: 0,
            text: line.to_string(),
            ranges,
        })
    });
    found.collect()
}

/// The header `---` belongs to the web with the documentation, the text begins after it.
fn without_front_matter(text: &'static str) -> &'static str {
    text.strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(text, |(_, text)| text.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_only_once() {
        for files in [&AIGENT, &BUILDERS, &PHPILOT, &ZED_FORK, &GPUI] {
            let entries = files.read_folder("").items;
            assert!(entries.is_sorted_by_key(|it| !it.is_folder));
            let mut paths: Vec<_> = entries.iter().map(|it| &it.path).collect();
            let count = paths.len();
            paths.sort();
            paths.dedup();
            assert_eq!(paths.len(), count);
        }
    }

    #[test]
    fn every_text_is_in_the_list_and_begins_with_its_heading() {
        for files in [&AIGENT, &BUILDERS, &PHPILOT, &ZED_FORK, &GPUI] {
            for (path, _) in files.texts {
                assert!(files.paths().any(|it| it == *path), "{path}");
                if path.starts_with("docs/") {
                    assert!(files.page(path).starts_with("# "), "{path}");
                }
            }
        }
    }

    #[test]
    fn text_is_found_by_case_by_whole_words_and_by_an_expression() {
        let text = "let total = Total::new();\nsubtotal\n";
        let lines = |query: SearchQuery| -> Vec<_> {
            let found = find_in_text(text, &regex_of(&query).unwrap());
            found.into_iter().map(|it| (it.line, it.ranges)).collect()
        };
        let query = |text: &str| SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        };
        assert_eq!(
            lines(query("total")),
            [(1, vec![4..9, 12..17]), (2, vec![3..8])]
        );
        let word = SearchQuery {
            is_whole_word: true,
            is_case_sensitive: true,
            ..query("total")
        };
        assert_eq!(lines(word).len(), 1);
        let regex = |text| SearchQuery {
            is_regex: true,
            ..query(text)
        };
        assert_eq!(lines(regex("^sub")).len(), 1);
        assert_eq!(regex_of(&regex("(")).unwrap_err(), "unclosed group");
    }

    #[test]
    fn file_says_why_it_has_no_text() {
        assert!(AIGENT.text("README.md").unwrap().contains("Aigent"));
        assert!(AIGENT.text("Cargo.toml").unwrap().contains("only the name"));
        assert!(AIGENT.text("extra/images/screenshot.png").is_err());
        assert!(AIGENT.text("missing.rs").is_err());
        assert_eq!(AIGENT.text(LOCKED).unwrap_err().causes().len(), 1);
    }
}
