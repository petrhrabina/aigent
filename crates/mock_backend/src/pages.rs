//! The pages of the documentation. The folders come out of the paths, so it is enough to write the
//! pages down.

use domain::{BackendError, Listing, Page, Result};

/// A page: a path of titles, such as `Guides/Testing/Unit Tests`, and a text.
#[derive(Clone)]
pub struct MockPage {
    path: String,
    /// `None` is a page that cannot be read on purpose.
    text: Option<String>,
}

pub fn page(path: &str, text: &str) -> MockPage {
    let title = path.rsplit('/').next().unwrap_or(path);
    MockPage {
        path: path.to_string(),
        text: Some(format!("# {title}\n\n{text}")),
    }
}

/// A real page, it has its title in the text already.
pub(crate) fn real_page(path: &str, text: &str) -> MockPage {
    MockPage {
        path: path.to_string(),
        text: Some(text.to_string()),
    }
}

pub(crate) fn broken_page(path: &str) -> MockPage {
    MockPage {
        path: path.to_string(),
        text: None,
    }
}

fn id_of(path: &str) -> String {
    path.to_lowercase().replace(' ', "-")
}

fn described(path: &str, is_folder: bool) -> Page {
    Page {
        id: id_of(path),
        title: path.rsplit('/').next().unwrap_or(path).to_string(),
        is_folder,
    }
}

/// The contents of one folder in the order in which the pages are written down.
pub fn read_folder(pages: &[MockPage], folder: &str) -> Result<Listing<Page>> {
    let mut found: Vec<Page> = Vec::new();
    for page in pages {
        let titles: Vec<_> = page.path.split('/').collect();
        let depth = if folder.is_empty() {
            0
        } else {
            folder.split('/').count()
        };
        if titles.len() <= depth || id_of(&titles[..depth].join("/")) != folder {
            continue;
        }
        let page = described(&titles[..=depth].join("/"), titles.len() > depth + 1);
        if !found.contains(&page) {
            found.push(page);
        }
    }

    if found.is_empty() && !folder.is_empty() {
        return Err(BackendError::not_found(format!("The folder {folder}")));
    }
    Ok(found.into())
}

/// The pages that have all words of `query` in their title.
pub fn search(pages: &[MockPage], query: &str) -> Listing<Page> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    pages
        .iter()
        .map(|page| described(&page.path, false))
        .filter(|page| {
            let title = page.title.to_lowercase();
            words.iter().all(|word| title.contains(word))
        })
        .collect::<Vec<_>>()
        .into()
}

pub fn text(pages: &[MockPage], id: &str) -> Result<String> {
    let page = pages
        .iter()
        .find(|page| id_of(&page.path) == id)
        .ok_or_else(|| BackendError::not_found(format!("The page {id}")))?;
    page.text.clone().ok_or_else(|| {
        BackendError::failed(
            format!("The page {id} cannot be read"),
            BackendError::failed(
                format!("cannot decode {id}.md"),
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                ),
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_from_the_paths() {
        let pages = [
            page("Introduction", "Hi."),
            page("Guides/Testing/Unit Tests", "Fast."),
            page("Guides/Installation", "Easy."),
            broken_page("Guides/Rollback"),
        ];
        let ids = |folder| -> Vec<_> {
            read_folder(&pages, folder)
                .unwrap()
                .items
                .into_iter()
                .map(|page| (page.id, page.is_folder))
                .collect()
        };

        assert_eq!(
            ids(""),
            [("introduction".into(), false), ("guides".into(), true)]
        );
        assert_eq!(
            ids("guides"),
            [
                ("guides/testing".into(), true),
                ("guides/installation".into(), false),
                ("guides/rollback".into(), false)
            ]
        );
        assert!(read_folder(&pages, "nowhere").is_err());
        assert_eq!(search(&pages, "tests UNIT").items.len(), 1);
        assert!(
            text(&pages, "guides/installation")
                .unwrap()
                .contains("Easy.")
        );
        assert_eq!(
            text(&pages, "guides/rollback").unwrap_err().causes().len(),
            2
        );
    }
}
