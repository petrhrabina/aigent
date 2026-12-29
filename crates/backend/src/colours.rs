//! The grammars for the colours of code, from the crate `grammars`.

use domain::{BackendError, Result};
use grammars::{Grammars, NoGrammar};
use language::{Grammar, Language};

/// The grammars of the language, see [`domain::Backend::grammars`].
pub(crate) fn load(
    grammars: Option<&Grammars>,
    language: &'static Language,
) -> Result<Vec<Grammar>> {
    let Some(grammars) = grammars else {
        return Ok(Vec::new());
    };
    match grammars.load(language) {
        Ok(loaded) => Ok(loaded),
        Err(NoGrammar::Unknown) => Ok(Vec::new()),
        Err(NoGrammar::NotDownloaded { reason, is_new }) if !is_new => {
            tracing::debug!(language = language.name, reason, "no colours for now");
            Ok(Vec::new())
        }
        // The language is not in it: the same download is for all of them.
        Err(NoGrammar::NotDownloaded { reason, .. }) => {
            Err(BackendError::refused(format!(
                "The colours of some languages have to be downloaded, and it has failed. \
                 The next file tries it again in a few minutes. {reason}"
            )))
        }
        Err(NoGrammar::Broken { reason }) => Err(BackendError::refused(format!(
            "{} has no colours. {reason}",
            language.name
        ))),
    }
}
