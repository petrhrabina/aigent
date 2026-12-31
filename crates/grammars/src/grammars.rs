//! The grammars that are not compiled in gpui-kit. A few are compiled here, the others are in one release on the web, which is
//! downloaded when the first file that needs one of them is opened, and stays in the folder of the
//! application.
//!
//! ```text
//! <folder>/<name of the release>/libtree-sitter-vue.dylib
//!                                queries/vue/{highlights,injections}.scm
//! ```
//!
//! **What is checked.** The hash of each archive is compiled in the application, so nothing else than
//! what was tried with this version is unpacked. The folder gets its name only when all of it is on
//! the disk. A library has to have the function of its grammar, and the grammar a version that
//! tree-sitter reads.
//!
//! **What is not.** A library is code that runs in this process. Nobody has read it, it has no
//! signature of its author, and it is not checked again when it is loaded: who can write to the folder
//! can write to the application too.

mod query;
mod release;
#[cfg(feature = "test-support")]
pub mod test_support;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use language::{Grammar, Language, Source};
use parking_lot::Mutex;

use query::Queries;

pub use release::{Archive, Release};

/// How long after a download that has failed the next file may try it again.
const PAUSE: Duration = Duration::from_mins(5);

/// Why a language has no grammar.
#[derive(Clone, Debug)]
pub enum NoGrammar {
    /// Nobody has one.
    Unknown,
    /// The download has failed. `is_new` when it was this call that has tried it, the others only
    /// learn of it.
    NotDownloaded { reason: String, is_new: bool },
    /// The release has it, but it cannot be used.
    Broken { reason: String },
}

/// The release in the folder of the application.
pub struct Grammars {
    folder: PathBuf,
    release: Release,
    /// Held over a download, so that there is one at a time and the others wait for it. When the last
    /// one has failed and why.
    failed: Mutex<Option<(Instant, String)>>,
}

impl Grammars {
    /// Nothing is downloaded until a language needs it.
    #[must_use]
    pub fn new(folder: PathBuf, release: Release) -> Self {
        Self {
            folder,
            release,
            failed: Mutex::default(),
        }
    }

    /// The grammar of the language, after those that are used inside of its files. One of those that
    /// cannot be used is left out. It reads the disk and can wait for the network.
    ///
    /// # Errors
    ///
    /// [`NoGrammar`] when the release does not have the language, was not downloaded, or cannot be
    /// used.
    pub fn load(
        &self,
        language: &'static Language,
    ) -> Result<Vec<Grammar>, NoGrammar> {
        match language.source {
            Source::Release { .. } => {}
            Source::Compiled => return Ok(vec![compiled(language)?]),
            Source::Kit(_) | Source::Nowhere => return Err(NoGrammar::Unknown),
        }
        let folder = self.release_folder()?;
        let mut grammars = Vec::new();
        load_with_inside(&folder, language, &mut HashSet::new(), &mut grammars)?;
        Ok(grammars)
    }

    /// The folder of the release, which is there after this.
    fn release_folder(&self) -> Result<PathBuf, NoGrammar> {
        let folder = self.folder.join(self.release.name);
        let mut failed = self.failed.lock();
        if folder.is_dir() {
            return Ok(folder);
        }
        if let Some((at, reason)) = failed.as_ref()
            && at.elapsed() < PAUSE
        {
            return Err(NoGrammar::NotDownloaded {
                reason: reason.clone(),
                is_new: false,
            });
        }
        let begun = Instant::now();
        match self.release.download(&folder) {
            Ok(()) => {
                *failed = None;
                tracing::info!(
                    release = self.release.name,
                    took = ?begun.elapsed(),
                    "the grammars were downloaded"
                );
                Ok(folder)
            }
            Err(error) => {
                let reason = format!("{error:#}");
                // Without a network it is no fault, and the user is told by the caller.
                tracing::warn!(reason, "the grammars were not downloaded");
                *failed = Some((Instant::now(), reason.clone()));
                Err(NoGrammar::NotDownloaded {
                    reason,
                    is_new: true,
                })
            }
        }
    }
}

/// The grammar that is compiled here. It needs neither the disk nor the network.
fn compiled(language: &'static Language) -> Result<Grammar, NoGrammar> {
    let (grammar, highlights) = match language.id {
        "csv" => (
            tree_sitter_csv::LANGUAGE_CSV,
            tree_sitter_csv::HIGHLIGHT_QUERY_CSV,
        ),
        "tsv" => (
            tree_sitter_csv::LANGUAGE_TSV,
            tree_sitter_csv::HIGHLIGHT_QUERY_TSV,
        ),
        _ => return Err(NoGrammar::Unknown),
    };
    Ok(Grammar {
        of: language,
        language: grammar.into(),
        highlights: query::coloured(highlights),
        injections: String::new(),
    })
}

/// Loads the languages inside first, so that they are known when the one around them is drawn.
fn load_with_inside(
    folder: &Path,
    language: &'static Language,
    seen: &mut HashSet<&'static str>,
    loaded: &mut Vec<Grammar>,
) -> Result<(), NoGrammar> {
    let Source::Release { library, queries } = language.source else {
        return Ok(());
    };
    if !seen.insert(language.kit_name()) {
        return Ok(());
    }
    let broken = |reason: String| {
        tracing::error!(language = language.name, reason, "a grammar is broken");
        NoGrammar::Broken { reason }
    };
    tracing::debug!(language = language.name, "a grammar is loaded");
    let grammar = open_library(folder, library).map_err(broken)?;
    let read = Queries::read(&folder.join("queries"), queries);
    let mut read = read
        .map_err(|error| broken(format!("Its queries cannot be read: {error}")))?;
    // The kit makes one query of the two, so a fault in one would take the other with it.
    let inside = read.name_inside(&grammar).unwrap_or_else(|error| {
        tracing::warn!(language = language.name, %error, "the injections are left out");
        read.injections.clear();
        Vec::new()
    });
    tree_sitter::Query::new(&grammar, &read.highlights)
        .map_err(|error| broken(format!("Its colours cannot be used: {error}")))?;

    let named = language.inside.iter().copied().filter_map(Language::called);
    for inside in inside.into_iter().chain(named) {
        if let Err(error) = load_with_inside(folder, inside, seen, loaded) {
            tracing::debug!(
                of = language.name,
                inside = inside.name,
                ?error,
                "left out"
            );
        }
    }
    loaded.push(Grammar {
        of: language,
        language: grammar,
        highlights: read.highlights,
        injections: read.injections,
    });
    Ok(())
}

fn open_library(folder: &Path, name: &str) -> Result<tree_sitter::Language, String> {
    let file = format!("libtree-sitter-{name}{}", std::env::consts::DLL_SUFFIX);
    let path = folder.join(file);
    #[expect(
        unsafe_code,
        reason = "a grammar of tree-sitter is a compiled C library, and no compiler can check what loading foreign code does"
    )]
    // SAFETY: the library is what the release has, and that one was tried with this version of
    // tree-sitter. It runs nothing when it is loaded.
    let library = unsafe { libloading::Library::new(&path) };
    let library = library.map_err(|error| {
        format!("The library {} cannot be loaded: {error}", path.display())
    })?;
    let function = format!("tree_sitter_{}", name.replace('-', "_"));
    #[expect(
        unsafe_code,
        reason = "the function of a grammar is found in its library by name, so its type is a promise of the grammar and not something a compiler sees"
    )]
    // SAFETY: each grammar has a function of this name and of this type, which returns a pointer to
    // tables that never change.
    let language = unsafe {
        let function: libloading::Symbol<
            unsafe extern "C" fn() -> tree_sitter::Language,
        > = library
            .get(function.as_bytes())
            .map_err(|error| format!("The library has no {function}: {error}"))?;
        function()
    };
    // The tables are in the library, so it stays loaded until the end.
    std::mem::forget(library);
    tree_sitter::Parser::new()
        .set_language(&language)
        .map_err(|error| error.to_string())?;
    Ok(language)
}
