//! What language servers say, in the terms of `domain`.

use std::path::Path;

use domain::{CodeDiagnostic, FileDiagnostics, Severity, Utf16Position};
use lsp_types::{
    Diagnostic, DiagnosticSeverity, NumberOrString, Position,
    PublishDiagnosticsParams,
};
use rpc::plugin::PluginId;

/// The versions of the protocol have a sign, ours begin at zero.
pub(crate) fn number(version: i32) -> u64 {
    version.max(0).unsigned_abs().into()
}

/// The path from the folder of the proxy, or the whole one of a file outside of it.
pub(crate) fn path_from(cwd: &Path, path: &Path) -> String {
    let inside = path.strip_prefix(cwd).unwrap_or(path);
    inside.to_string_lossy().into_owned()
}

/// `None` for what is no file of this computer: nothing can show it.
pub(crate) fn diagnostics_of(
    cwd: &Path,
    server: PluginId,
    told: PublishDiagnosticsParams,
) -> Option<FileDiagnostics> {
    let Ok(path) = told.uri.to_file_path() else {
        tracing::debug!(uri = %told.uri, "diagnostics of what is no file");
        return None;
    };
    Some(FileDiagnostics {
        cwd: cwd.to_path_buf(),
        path: path_from(cwd, &path),
        server: server.0,
        revision: told.version.map(number),
        items: told.diagnostics.into_iter().map(diagnostic).collect(),
    })
}

fn diagnostic(it: Diagnostic) -> CodeDiagnostic {
    let position = |position: Position| Utf16Position {
        line: position.line,
        column: position.character,
    };
    CodeDiagnostic {
        range: position(it.range.start)..position(it.range.end),
        severity: match it.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Info,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            // One that does not say is taken for the worst.
            _ => Severity::Error,
        },
        code: it.code.map(|code| match code {
            NumberOrString::Number(number) => number.to_string(),
            NumberOrString::String(text) => text,
        }),
        source: it.source,
        message: it.message,
    }
}
