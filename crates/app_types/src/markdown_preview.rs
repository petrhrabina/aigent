//! What a Markdown preview tab shows: plain data, shared by the live tab and the stored session.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::doc::DocContent;

/// The file extensions, in lower case, of the files a Markdown preview can be opened for.
pub(crate) const MARKDOWN_EXTENSIONS: [&str; 3] = ["md", "markdown", "mdx"];

/// The document a Markdown preview renders.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MarkdownPreviewSource {
    /// A file, by its path.
    File(PathBuf),
    /// An untitled document that is not on disk, by its name.
    Scratch(String),
    /// A page of the project the bridge makes, by its route: `/server/storage`.
    Page(String),
}

impl MarkdownPreviewSource {
    /// The source for a document with `content`, or `None` for a document that is neither a
    /// file nor an untitled one.
    pub fn from_content(content: &DocContent) -> Option<Self> {
        match content {
            DocContent::File { path, .. } => Some(Self::File(path.clone())),
            DocContent::Scratch { name, .. } => Some(Self::Scratch(name.clone())),
            DocContent::Local | DocContent::History(_) => None,
        }
    }

    /// The name of the document: the file's name, or the untitled document's.
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            Self::Scratch(name) => name.clone(),
            Self::Page(route) => route.clone(),
        }
    }

    /// The title of the preview's tab. A page has one of its own, this is the one until it is
    /// known.
    pub fn title(&self) -> String {
        match self {
            Self::File(_) | Self::Scratch(_) => format!("Preview {}", self.name()),
            Self::Page(route) => route.clone(),
        }
    }

    /// The folder relative links and images of the document are resolved in.
    pub fn base_dir(&self) -> Option<&Path> {
        match self {
            Self::File(path) => path.parent(),
            Self::Scratch(_) | Self::Page(_) => None,
        }
    }
}

/// Whether `path` names a Markdown file, by its extension.
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            MARKDOWN_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rpc::buffer::BufferId;

    use super::{MarkdownPreviewSource, is_markdown_path};
    use crate::doc::{DocContent, DocHistory};

    #[test]
    fn markdown_files_are_known_by_extension() {
        for (path, expected) in [
            ("notes.md", true),
            ("docs/Guide.MARKDOWN", true),
            ("page.mdx", true),
            ("a.txt", false),
            ("md", false),
            ("archive.md.bak", false),
        ] {
            assert_eq!(is_markdown_path(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn the_title_names_the_file() {
        let file = MarkdownPreviewSource::File(PathBuf::from("/work/docs/guide.md"));
        assert_eq!(file.title(), "Preview guide.md");
        assert_eq!(file.base_dir(), Some(Path::new("/work/docs")));
        let scratch = MarkdownPreviewSource::Scratch("Untitled-1".to_string());
        assert_eq!(scratch.title(), "Preview Untitled-1");
        assert_eq!(scratch.base_dir(), None);
        let page = MarkdownPreviewSource::Page("/server".to_string());
        assert_eq!(page.title(), "/server");
        assert_eq!(page.base_dir(), None);
    }

    #[test]
    fn only_files_and_untitled_documents_have_a_source() {
        let path = PathBuf::from("/work/a.md");
        let file = DocContent::File {
            path: path.clone(),
            read_only: false,
        };
        assert_eq!(
            MarkdownPreviewSource::from_content(&file),
            Some(MarkdownPreviewSource::File(path.clone()))
        );
        let scratch = DocContent::Scratch {
            id: BufferId::next(),
            name: "Untitled-2".to_string(),
        };
        assert_eq!(
            MarkdownPreviewSource::from_content(&scratch),
            Some(MarkdownPreviewSource::Scratch("Untitled-2".to_string()))
        );
        assert_eq!(
            MarkdownPreviewSource::from_content(&DocContent::Local),
            None
        );
        let history = DocContent::History(DocHistory {
            path,
            version: "head".to_string(),
        });
        assert_eq!(MarkdownPreviewSource::from_content(&history), None);
    }
}
