//! The list of files of a folder and a search in their texts, both in its proxy.

use std::io;
use std::path::Path;

use domain::{BackendError, Listing, Result, SearchId, SearchQuery};
use rpc::proxy::{ProxyRequest, ProxyResponse};

use crate::{LocalBackend, no_answer};
use root::Error as NoAnswer;

pub(crate) fn file_paths(
    backend: &LocalBackend,
    cwd: &Path,
) -> Result<Listing<String>> {
    let what = format!("The files of {}", cwd.display());
    let answer = backend.ask(cwd, |proxy| {
        proxy.request(ProxyRequest::GetFiles {
            left_out: backend.left_out(),
        })
    });
    let items = match answer? {
        Ok(ProxyResponse::GetFilesResponse { items }) => items,
        Ok(_) => return Err(no_answer(&what, NoAnswer::Unexpected)),
        Err(error) => return Err(no_answer(&what, error)),
    };
    let mut listing = Listing {
        items: Vec::with_capacity(items.len()),
        problems: Vec::new(),
    };
    for path in items {
        match path.strip_prefix(cwd).unwrap_or(&path).to_str() {
            Some(path) => listing.items.push(path.to_string()),
            None => listing.problems.push(BackendError::failed(
                format!("{} is left out, its name is no text", path.display()),
                io::Error::from(io::ErrorKind::InvalidData),
            )),
        }
    }
    Ok(listing)
}

pub(crate) fn start(
    backend: &LocalBackend,
    cwd: &Path,
    query: &SearchQuery,
    search: SearchId,
) -> Result<()> {
    let request = ProxyRequest::GlobalSearch {
        search: search.number(),
        pattern: query.text.clone(),
        case_sensitive: query.is_case_sensitive,
        whole_word: query.is_whole_word,
        is_regex: query.is_regex,
        left_out: backend.left_out(),
    };
    match backend.ask(cwd, |proxy| proxy.request(request))? {
        Ok(_) => Ok(()),
        Err(error) => {
            let what = format!("The files of {}", cwd.display());
            Err(no_answer(&what, error))
        }
    }
}
