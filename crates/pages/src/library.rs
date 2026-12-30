//! The pages of all templates of one kind. It remembers which of them have something to show: without that
//! a list of fifty pages can take seconds, when their queries look through many records for nothing.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use domain::{BackendError, Listing, Page, PageContent, PageScope, Result};

use crate::{
    page::{Answers, Reads},
    template::Template,
    templates::{File, Templates, stem},
};

/// Opens what answers the queries of one page. All of them see one state of the data.
type Open = Box<dyn Fn(&PageScope) -> Result<Box<dyn Answers>> + Send + Sync>;

type PageKey = (PageScope, String);

pub struct Library {
    open: Open,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    templates: Templates,
    /// Grows with each change. An answer from before the last one is not remembered.
    changes: u64,
    /// Whether the page has something to show.
    offered: HashMap<PageKey, (bool, Reads)>,
    /// For whom it is being asked just now, once for each question.
    asking: Vec<PageScope>,
    /// The pages that somebody has read since their last change.
    read: HashMap<PageKey, Reads>,
}

/// What may be another one after a change.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    /// Of the pages that somebody has read.
    pub pages: Vec<(PageScope, String)>,
    /// Which pages have something to show, or their titles, icons and order.
    pub has_list: bool,
}

/// A page in the list, in the order of the list.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Listed {
    /// One without an order comes after the others.
    order: (bool, Option<i64>),
    lowercase: String,
    id: String,
    title: String,
    icon: Option<String>,
}

impl Listed {
    /// A file that cannot be read is there by its name.
    fn new(id: &str, template: Option<&Template>) -> Self {
        let title = template
            .map_or_else(|| stem(id), |it| &it.title)
            .to_string();
        let order = template.and_then(|it| it.order);
        Self {
            order: (order.is_none(), order),
            lowercase: title.to_lowercase(),
            id: id.to_string(),
            title,
            icon: template.and_then(|it| it.icon.clone()),
        }
    }

    fn page(self) -> Page {
        Page {
            id: self.id,
            title: self.title,
            icon: self.icon,
            is_folder: false,
        }
    }
}

impl Library {
    pub fn new(
        templates: Templates,
        open: impl Fn(&PageScope) -> Result<Box<dyn Answers>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            open: Box::new(open),
            state: Mutex::new(State {
                templates,
                ..State::default()
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn templates(&self) -> Templates {
        self.state().templates.clone()
    }

    /// Takes these templates in place of those before.
    pub fn set_templates(&self, templates: Templates) -> Changed {
        let mut state = self.state();
        let different = state.templates.differences(&templates);
        if different.is_empty() {
            return Changed::default();
        }
        state.templates = templates;
        state.changes += 1;
        let is_same = |id: &String| different.binary_search(id).is_err();
        state.offered.retain(|(_, id), _| is_same(id));
        let changed = state.read.extract_if(|(_, id), _| !is_same(id));
        Changed {
            pages: changed.map(|(key, _)| key).collect(),
            has_list: true,
        }
    }

    /// The rows of these views are others now, for the owners that `is_of` says.
    pub fn views_changed(
        &self,
        views: &BTreeSet<String>,
        is_of: impl Fn(&PageScope) -> bool,
    ) -> Changed {
        let mut state = self.state();
        state.changes += 1;
        let is_other =
            |scope: &PageScope, reads: &Reads| is_of(scope) && reads.has_any(views);
        let known = state.offered.len();
        state
            .offered
            .retain(|(scope, _), (_, reads)| !is_other(scope, reads));
        // An answer that is just being found can be from before the change.
        let has_list =
            state.offered.len() < known || state.asking.iter().any(&is_of);
        let changed = state
            .read
            .extract_if(|(scope, _), reads| is_other(scope, reads));
        Changed {
            pages: changed.map(|(key, _)| key).collect(),
            has_list,
        }
    }

    fn is_offered(
        &self,
        scope: &PageScope,
        id: &str,
        template: &Template,
    ) -> Result<bool> {
        let key = (scope.clone(), id.to_string());
        let changes = {
            let mut state = self.state();
            if let Some((is_offered, _)) = state.offered.get(&key) {
                return Ok(*is_offered);
            }
            state.asking.push(scope.clone());
            state.changes
        };
        let answers = (self.open)(scope);
        let found = answers.map(|mut it| template.is_offered(it.as_mut()));
        let mut state = self.state();
        if let Some(place) = state.asking.iter().position(|it| it == scope) {
            state.asking.swap_remove(place);
        }
        let (is_offered, reads) = found?;
        if state.changes == changes {
            state.offered.insert(key, (is_offered, reads));
        }
        Ok(is_offered)
    }

    /// The pages whose ids begin with `prefix` and that have something to show, in their order.
    fn listed(&self, scope: &PageScope, prefix: &str) -> Result<Vec<Listed>> {
        let mut listed = Vec::new();
        for (id, file) in &self.templates().0 {
            if !id.starts_with(prefix) {
                continue;
            }
            match file.template(id) {
                Ok(template) => {
                    if self.is_offered(scope, id, template)? {
                        listed.push(Listed::new(id, Some(template)));
                    }
                }
                // The page itself says why.
                Err(_) => listed.push(Listed::new(id, None)),
            }
        }
        listed.sort();
        Ok(listed)
    }

    /// The pages and the folders in one folder, the root has an empty id. A folder has the place of the
    /// first page in it.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when no template is in the folder. Fails when the data
    /// cannot be opened.
    pub fn folder(&self, scope: &PageScope, folder: &str) -> Result<Listing<Page>> {
        let prefix = match folder {
            "" => String::new(),
            folder => format!("{folder}/"),
        };
        let is_there = |templates: Templates| {
            templates.0.keys().any(|it| it.starts_with(&prefix))
        };
        if !folder.is_empty() && !is_there(self.templates()) {
            return Err(BackendError::not_found(format!("The folder {folder}")));
        }
        let mut pages: Vec<Page> = Vec::new();
        for listed in self.listed(scope, &prefix)? {
            let page = match listed.id[prefix.len()..].split_once('/') {
                None => listed.page(),
                Some((name, _)) => Page {
                    id: format!("{prefix}{name}"),
                    title: name.to_string(),
                    icon: None,
                    is_folder: true,
                },
            };
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
        Ok(pages.into())
    }

    /// The pages of all folders that have something to show and all words of `query` in their titles.
    ///
    /// # Errors
    ///
    /// Fails when the data cannot be opened.
    pub fn search(&self, scope: &PageScope, query: &str) -> Result<Listing<Page>> {
        let query = query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let mut listed = self.listed(scope, "")?;
        listed.retain(|it| words.iter().all(|word| it.lowercase.contains(word)));
        let pages = listed.into_iter().map(Listed::page).collect::<Vec<_>>();
        Ok(pages.into())
    }

    fn file(&self, id: &str) -> Option<Arc<File>> {
        self.state().templates.0.get(id).cloned()
    }

    fn evaluate(&self, scope: &PageScope, id: &str) -> Result<(PageContent, Reads)> {
        let file = self
            .file(id)
            .ok_or_else(|| BackendError::not_found(format!("The page {id}")))?;
        let template = file.template(id)?;
        let mut answers = (self.open)(scope)?;
        Ok(template.evaluate(answers.as_mut()))
    }

    /// The page with the data of now.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such page. Fails when its template or the
    /// data cannot be read.
    pub fn page(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        Ok(self.evaluate(scope, id)?.0)
    }

    /// The same, and from now on a change that can make it another page has it in [`Changed::pages`],
    /// once.
    ///
    /// # Errors
    ///
    /// Those of [`Self::page`]. A page that has failed is not followed: only another template helps
    /// it.
    pub fn follow(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        let key = (scope.clone(), id.to_string());
        let changes = {
            let mut state = self.state();
            // Until it is known what it reads, any change can be one of it.
            state.read.insert(key.clone(), Reads::Anything);
            state.changes
        };
        let evaluated = self.evaluate(scope, id);
        let mut state = self.state();
        if state.changes == changes {
            let reads = match &evaluated {
                Ok((_, reads)) => reads.clone(),
                // Only another file helps, which is always a change.
                Err(_) => Reads::Views(BTreeSet::new()),
            };
            state.read.insert(key, reads);
        }
        Ok(evaluated?.0)
    }
}
