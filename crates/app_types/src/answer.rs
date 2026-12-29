use std::fmt::Display;

use rpc::RpcError;

/// Logs the error a request to the proxy ended with, at the level its cause has: DEBUG for what
/// is so in ordinary use, such as a language server without the feature.
pub fn log_request_error(what: impl Display, err: &RpcError) {
    let RpcError { code, message } = err;
    if err.is_expected() {
        tracing::debug!("{what}: no answer: {message} (code {code})");
    } else {
        tracing::warn!("{what} failed: {message} (code {code})");
    }
}
