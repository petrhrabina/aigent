//! The field with the name of a page: a list of those of the workspace and of its projects with a search.

use gpui_kit::component::{
    ActiveTheme, Sizable, h_flex,
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectState},
};
use gpui_kit::{
    AnyElement, App, AppContext, Entity, IntoElement, ParentElement, SharedString,
    Styled, Window, div,
};
use page::NamedPage;

pub(crate) type PageChoice = SelectState<SearchableVec<PageItem>>;

#[derive(Clone)]
pub(crate) struct PageItem {
    page: NamedPage,
    /// What is said for the page in one line.
    title: SharedString,
    /// In small letters, for the search.
    text: String,
}

impl From<NamedPage> for PageItem {
    fn from(page: NamedPage) -> Self {
        let title = match &page.project {
            Some(project) => format!("{project}: {}", page.title),
            None => page.title.clone(),
        };
        Self {
            text: format!("{title} {}", page.name).to_lowercase(),
            title: title.into(),
            page,
        }
    }
}

impl SearchableListItem for PageItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.page.name
    }

    /// The words can be in any order, as in the search of the sidebar.
    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        query.split_whitespace().all(|it| self.text.contains(it))
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // What is not in the list has no other title than its name.
        let name =
            (self.page.title != self.page.name).then(|| self.page.name.clone());
        h_flex()
            .gap_2()
            .min_w_0()
            .child(div().flex_shrink_0().child(self.title.clone()))
            .children(name.map(|name| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(name)
            }))
    }
}

/// The pages with the one that is written, which need not be there any more.
fn items(pages: &[PageItem], chosen: Option<&str>) -> SearchableVec<PageItem> {
    let is_known = |name: &str| pages.iter().any(|it| it.page.name == name);
    let unknown = chosen.filter(|it| !is_known(it)).map(|name| {
        PageItem::from(NamedPage {
            name: name.to_string(),
            title: name.to_string(),
            project: None,
        })
    });
    SearchableVec::new(
        unknown
            .into_iter()
            .chain(pages.iter().cloned())
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn page_choice(
    pages: &[PageItem],
    chosen: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PageChoice> {
    let items = items(pages, chosen);
    cx.new(|cx| {
        let mut choice = SelectState::new(items, None, window, cx).searchable(true);
        if let Some(chosen) = chosen {
            choice.set_selected_value(&chosen.to_string(), window, cx);
        }
        choice
    })
}

/// One that is not required can be taken out again.
pub(crate) fn page_field(
    choice: &Entity<PageChoice>,
    is_required: bool,
) -> AnyElement {
    Select::new(choice)
        .small()
        .placeholder("Choose a page")
        .search_placeholder("Search pages")
        .accessibility_label("Page")
        .cleanable(!is_required)
        .into_any_element()
}

/// Gives the field these pages, what is chosen stays.
pub(crate) fn set_pages(
    choice: &Entity<PageChoice>,
    pages: &[PageItem],
    window: &mut Window,
    cx: &mut App,
) {
    choice.update(cx, |choice, cx| {
        let chosen = choice.selected_value().cloned();
        choice.set_items(items(pages, chosen.as_deref()), window, cx);
        if let Some(chosen) = &chosen {
            choice.set_selected_value(chosen, window, cx);
        }
    });
}
