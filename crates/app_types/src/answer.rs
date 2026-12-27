use std::fmt::Display;

use rpc::{RpcError, proxy::ProxyResponse};

/// Logs that a request to the proxy got no answer to use: an error, or an answer to another
/// request. `what` names what was asked for, and of which file.
pub fn log_no_answer(what: impl Display, answer: &Result<ProxyResponse, RpcError>) {
    match answer {
        // Its text is not logged: it can be that of a file.
        Ok(_) => tracing::error!("{what}: the proxy answered another request"),
        Err(err) => log_request_error(what, err),
    }
}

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
