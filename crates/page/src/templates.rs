//! The files of templates in a folder and in the folders inside of it.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, OnceLock},
};

use crate::{Error, template::Template};

/// The end of the names of the files.
const EXTENSION: &str = "mdx";

/// Templates by their ids: the path of the file from its folder, such as `guides/testing.mdx`.
#[derive(Clone, Default)]
pub struct Templates(pub(crate) BTreeMap<String, Arc<File>>);

pub(crate) struct File {
    source: Result<String, Error>,
    /// It is read when somebody needs it.
    template: OnceLock<Template>,
}

impl File {
    /// The template, or why the file cannot be read. One with mistakes is a template too.
    pub(crate) fn template(&self, id: &str) -> Result<&Template, Error> {
        let source = self.source.as_ref().map_err(Clone::clone)?;
        Ok(self
            .template
            .get_or_init(|| Template::parse(stem(id), source)))
    }
}

/// The name of the file without its folders and its end.
pub(crate) fn stem(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.strip_suffix(".mdx").unwrap_or(name)
}

impl Templates {
    /// Reads the files in `folder`, but for those in its folder `left_out`. A folder that is not there is
    /// empty. What could not be read as a whole is among the problems, a file that could not says so in
    /// place of its page.
    #[must_use]
    pub fn read(folder: &Path, left_out: Option<&str>) -> (Self, Vec<Error>) {
        let mut templates = Self::default();
        let mut problems = Vec::new();
        let mut folders = vec![(folder.to_path_buf(), String::new())];
        while let Some((folder, prefix)) = folders.pop() {
            let entries = fs::read_dir(&folder)
                .and_then(std::iter::Iterator::collect::<io::Result<Vec<_>>>);
            let entries = match entries {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    problems.push(Error::FolderNotRead {
                        folder,
                        source: Arc::new(error),
                    });
                    continue;
                }
            };
            for entry in entries {
                let (path, name) = (entry.path(), entry.file_name());
                let name = name.to_string_lossy();
                // Also a file that an editor puts next to the one it saves.
                if name.starts_with('.') {
                    continue;
                }
                let id = format!("{prefix}{name}");
                // A link to a folder is not followed, it could lead around for ever.
                if entry.file_type().is_ok_and(|it| it.is_dir()) {
                    if left_out != Some(id.as_str()) {
                        folders.push((path, format!("{id}/")));
                    }
                } else if path.extension().is_some_and(|it| it == EXTENSION) {
                    let source = fs::read_to_string(&path).map_err(|error| {
                        Error::PageNotRead {
                            id: id.clone(),
                            source: Arc::new(error),
                        }
                    });
                    templates.insert(&id, source);
                }
            }
        }
        (templates, problems)
    }

    /// Puts there the text of a file, or why it could not be read.
    pub fn insert(&mut self, id: &str, source: Result<String, Error>) {
        let file = File {
            source,
            template: OnceLock::new(),
        };
        self.0.insert(id.to_string(), Arc::new(file));
    }

    /// Takes the file away.
    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    /// Whether there is no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The ids of the files that are others there, or are only in one of the two.
    pub(crate) fn differences(&self, other: &Self) -> Vec<String> {
        let ids = self.0.keys().chain(other.0.keys());
        let mut different: Vec<_> = ids
            .filter(|id| match (self.0.get(*id), other.0.get(*id)) {
                (Some(one), Some(two)) => match (&one.source, &two.source) {
                    (Ok(one), Ok(two)) => one != two,
                    (Err(one), Err(two)) => !one.is_same(two),
                    _ => true,
                },
                _ => true,
            })
            .cloned()
            .collect();
        different.sort();
        different.dedup();
        different
    }
}
