//! For which files a plugin or a server is.

use std::path::Path;

pub(crate) struct DocumentFilter {
    /// The document must have this language id, if it exists
    pub language_id: Option<String>,
    /// The document's path must match this glob, if it exists
    pub pattern: Option<globset::GlobMatcher>,
    // TODO: URI Scheme from lsp-types document filter
}
impl DocumentFilter {
    /// Constructs a document filter from the LSP version
    /// This ignores any fields that are badly constructed
    pub(crate) fn from_lsp_filter_loose(
        filter: &lsp_types::DocumentFilter,
    ) -> DocumentFilter {
        DocumentFilter {
            language_id: filter.language.clone(),
            // TODO: clean this up
            pattern: filter
                .pattern
                .as_deref()
                .and_then(|pattern| match globset::Glob::new(pattern) {
                    Ok(glob) => Some(glob),
                    Err(err) => {
                        tracing::warn!(
                            "a document filter's pattern {pattern:?} is not a glob \
                             and is ignored: {err:#}"
                        );
                        None
                    }
                })
                .map(|x| globset::Glob::compile_matcher(&x)),
        }
    }
}

/// Whether one of the filters lets the document through. One without a language goes to all.
pub(crate) fn is_for(
    filters: &[DocumentFilter],
    language_id: Option<&str>,
    path: Option<&Path>,
) -> bool {
    let Some(language_id) = language_id else {
        return true;
    };
    filters.iter().any(|filter| {
        let named = filter.language_id.as_deref();
        let pattern = filter.pattern.as_ref().zip(path);
        named.is_none_or(|named| named == language_id)
            && pattern.is_none_or(|(pattern, path)| pattern.is_match(path))
    })
}
