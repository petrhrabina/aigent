//! The languages the application knows: how a file is recognised, how it is edited, and where the
//! grammar for its colours comes from. gpui-kit draws the colours and does the edits, this crate
//! knows nothing of a window.
//!
//! The most used grammars are compiled in the kit. The others are in a release on the web, the
//! crate `grammars` gets them from there.

mod indent;
mod table;

use std::path::Path;

pub use indent::Indent;
pub use table::LANGUAGES;

/// How a line is turned into a comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comment {
    /// What starts a comment that ends with the line.
    Line(&'static str),
    /// What the lines are put between.
    Block(&'static str, &'static str),
}

/// Where the grammar of a language comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// It is compiled in the kit under this name.
    Kit(&'static str),
    /// It is in the release: the name of the library and the folder of the queries.
    Release {
        library: &'static str,
        queries: &'static str,
    },
    /// It is compiled in the crate `grammars`, as neither the kit nor the release has it.
    Compiled,
    /// Nobody has it, so the language has no colours.
    Nowhere,
}

/// A row of the table.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// The name in the kit, for one whose grammar is not compiled there.
    pub id: &'static str,
    /// The name for the user.
    pub name: &'static str,
    /// Names of files, without regard to the case.
    files: &'static [&'static str],
    /// The ends of names of files after a dot, in lower case.
    extensions: &'static [&'static str],
    pub comment: Option<Comment>,
    /// The indent of a file that has none yet.
    pub indent: Indent,
    /// The brackets that are closed by themselves and between which Enter indents.
    pub brackets: &'static [(&'static str, &'static str)],
    /// The quotes that are closed by themselves.
    pub quotes: &'static str,
    /// The expression for a line after which the next one is indented, besides an open bracket.
    pub opens: Option<&'static str>,
    pub source: Source,
    /// The languages inside of its files that only the text of the file names, so the queries do
    /// not tell of them.
    pub inside: &'static [&'static str],
}

/// What the colours of a language need, for one that is not compiled in the kit.
#[derive(Clone, Debug)]
pub struct Grammar {
    /// The language it is of.
    pub of: &'static Language,
    pub language: tree_sitter::Language,
    /// The query of the colours, with the names that the kit has for them.
    pub highlights: String,
    /// The query of the places written in another language.
    pub injections: String,
}

impl Language {
    /// A file of no language.
    pub const PLAIN: &'static Self = &table::PLAIN;

    /// The language by the name of the file, or else by its extension.
    #[must_use]
    pub fn of_path(path: &str) -> &'static Self {
        let name = Path::new(path).file_name().unwrap_or_default();
        let name = name.to_string_lossy().to_lowercase();
        let has_name = |it: &&Self| it.files.iter().any(|file| *file == name);
        if let Some(found) = LANGUAGES.iter().find(has_name) {
            return found;
        }
        // The longest one decides: `blade.php` before `php`.
        let mut rest = name.as_str();
        while let Some((_, extension)) = rest.split_once('.') {
            if let Some(found) = Self::of_extension(extension) {
                return found;
            }
            rest = extension;
        }
        Self::PLAIN
    }

    fn of_extension(extension: &str) -> Option<&'static Self> {
        let mut all = LANGUAGES.iter();
        all.find(|it| it.extensions.contains(&extension))
    }

    /// The language that a query or a block of code calls so: by the id, the name for the user or an
    /// extension.
    #[must_use]
    pub fn called(name: &str) -> Option<&'static Self> {
        let name = name.to_lowercase();
        let mut all = LANGUAGES.iter();
        let named = all.find(|it| it.id == name || it.name.to_lowercase() == name);
        named.or_else(|| Self::of_extension(&name))
    }

    /// Whether its colours come from the crate `grammars`, after the first file that needs them.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        matches!(self.source, Source::Release { .. } | Source::Compiled)
    }

    /// The name in the kit. Languages with one grammar compiled there share it.
    #[must_use]
    pub fn kit_name(&self) -> &'static str {
        match self.source {
            Source::Kit(name) => name,
            Source::Release { .. } | Source::Compiled | Source::Nowhere => self.id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_recognised_by_its_name_and_then_by_its_longest_extension() {
        for (path, name) in [
            ("src/main.rs", "Rust"),
            ("SRC/MAIN.RS", "Rust"),
            ("web/App.TSX", "TypeScript React"),
            ("web/old.jsx", "JavaScript React"),
            ("eslint.config.mjs", "JavaScript"),
            ("view.blade.php", "Blade"),
            ("Order.php", "PHP"),
            ("Taskfile.yml", "YAML"),
            ("phpstan.neon", "YAML"),
            ("docs/intro.mdx", "Markdown"),
            ("Cargo.lock", "TOML"),
            ("prices.csv", "CSV"),
            ("prices.tsv", "TSV"),
            ("Makefile", "Makefile"),
            ("deploy/Dockerfile", "Dockerfile"),
            ("CMakeLists.txt", "CMake"),
            (".zshrc", "Shell Script"),
            (".git/COMMIT_EDITMSG", "Git Commit"),
            ("rtl/counter.svh", "SystemVerilog"),
            ("LICENSE", "Plain Text"),
            ("data.unknown", "Plain Text"),
            ("rs", "Plain Text"),
            ("", "Plain Text"),
        ] {
            assert_eq!(Language::of_path(path).name, name, "{path}");
        }
    }

    #[test]
    fn a_language_is_found_by_what_queries_and_blocks_of_code_call_it() {
        for (called, name) in [
            ("rust", "Rust"),
            ("rs", "Rust"),
            ("c++", "C++"),
            ("cpp", "C++"),
            ("bash", "Shell Script"),
            ("hbs", "Handlebars"),
        ] {
            let found = Language::called(called).map(|it| it.name);
            assert_eq!(found, Some(name), "{called}");
        }
        assert_eq!(Language::called("mermaid"), None);
        assert_eq!(Language::called(""), None);
    }
}
