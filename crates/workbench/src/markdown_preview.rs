//! The Markdown preview: an editor tab that shows a Markdown document rendered, follows the
//! document's buffer while it is edited and scrolls with its editor.
//!
//! The tab is [`EditorTabChild::MarkdownPreview`]. What it shows, a [`MarkdownPreviewSource`], is
//! in its [`PreviewTab`], as links change it. A page of the project is
//! [`crate::page_view`]'s. The rendering is `markdown_view`'s; what it needs from the
//! application comes from [`crate::markdown_host`].

use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use app_types::{
    doc::DocContent,
    editor_tab::EditorTabChild,
    id::{EditorTabId, MarkdownPreviewId},
    markdown_preview::{MarkdownPreviewSource, is_markdown_path},
    split::SplitDirection,
};
use editor::{EditorData, doc::Doc};
use floem::{
    IntoView, ParentView, Timer, View,
    event::{EventPropagation, listener},
    kurbo::{Rect, Vec2},
    reactive::{Effect, Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::pointer::PointerButton,
    views::{
        Decorators, Empty, Stack,
        editor::{core::buffer::rope_text::RopeText, id::EditorId},
    },
};
use itertools::Itertools;
use language::language::LapceLanguage;
use markdown::LinkTarget;
use markdown_view::{MarkdownScroll, markdown_view_with_scroll};
use settings::{color::LapceColor, icon::LapceIcons};

use crate::{
    editor_tab::{EditorTabChildViewInfo, EditorTabData},
    main_split::MainSplitData,
    markdown_host::{markdown_callbacks, markdown_theme},
    page_view::page_view,
    preview_bar::preview_bar,
    preview_state::{PreviewTab, follow_history},
};

/// How long the preview waits after an edit before it renders the document again.
pub(crate) const REPARSE_DEBOUNCE: Duration = Duration::from_millis(120);

/// How long after the preview has scrolled the editor the editor's scrolling is not sent back
/// to the preview.
const SCROLL_ECHO_GUARD: Duration = Duration::from_millis(250);

/// The preview source of a document with `content` in `language`, or `None` when it is not a
/// Markdown document: Markdown is known by the language of the document or by the file's
/// extension.
pub(crate) fn preview_source(
    content: &DocContent,
    language: LapceLanguage,
) -> Option<MarkdownPreviewSource> {
    let source = MarkdownPreviewSource::from_content(content)?;
    let by_extension = match &source {
        MarkdownPreviewSource::File(path) => is_markdown_path(path),
        MarkdownPreviewSource::Scratch(_) | MarkdownPreviewSource::Page(_) => false,
    };
    (by_extension || language == LapceLanguage::Markdown).then_some(source)
}

/// The longest title of a tab, in characters.
const MAX_TITLE: usize = 40;

/// The icon and the title of a preview's tab.
pub(crate) fn tab_view_info(
    main_split: MainSplitData,
    id: MarkdownPreviewId,
) -> Memo<EditorTabChildViewInfo> {
    Memo::new(move |_| {
        let config = main_split.common.config.get();
        let title = main_split.preview_title(id);
        let name = match title.char_indices().nth(MAX_TITLE) {
            Some((end, _)) => format!("{}\u{2026}", title[..end].trim_end()),
            None => title,
        };
        let icon = match main_split.previews.source(id) {
            Some(MarkdownPreviewSource::Page(route)) => {
                main_split.pages.icon(&route)
            }
            _ => LapceIcons::OPEN_PREVIEW,
        };
        EditorTabChildViewInfo {
            icon: config.ui_svg(icon),
            color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
            name,
            path: None,
            confirmed: None,
            is_pristine: true,
        }
    })
}

impl MainSplitData {
    /// Opens the preview of the Markdown document in the active editor: in the editor's own tab
    /// group, or with `to_the_side` in the group next to it, which is made if there is none.
    ///
    /// A document that has a preview gets no second one: the one it has is brought to the front
    /// and focused. Does nothing when the active editor shows no Markdown document.
    pub fn open_markdown_preview(&self, to_the_side: bool) {
        let Some(editor) = self.active_editor.get_untracked() else {
            tracing::debug!("no active editor to open a markdown preview for");
            return;
        };
        let source = Effect::untrack(|| self.preview_source_of(&editor));
        let Some(source) = source else {
            tracing::debug!(
                "the active editor shows no markdown document, no preview is opened"
            );
            return;
        };
        self.previews.wanted(&source);
        if let Some(existing) = Effect::untrack(|| self.preview_tab(&source)) {
            self.focus_child(&existing.child);
            return;
        }
        let Some(source_tab_id) = self.active_editor_tab.get_untracked() else {
            return;
        };
        let child = self.previews.create(source);
        if to_the_side {
            self.add_markdown_preview_to_the_side(source_tab_id, child);
        } else if let Some(editor_tab) = self.editor_tab_of(source_tab_id) {
            add_tab_child(editor_tab, child);
        }
    }

    pub(crate) fn editor_tab_of(
        &self,
        id: EditorTabId,
    ) -> Option<RwSignal<EditorTabData>> {
        self.editor_tabs
            .with_untracked(|editor_tabs| editor_tabs.get(&id).copied())
    }

    /// Shows `preview` in the tab group after `source_tab_id` in layout order, or in a new one
    /// beside it when it is the last. The focus stays in the source's group.
    pub(crate) fn add_markdown_preview_to_the_side(
        &self,
        source_tab_id: EditorTabId,
        preview: EditorTabChild,
    ) {
        let order: Vec<EditorTabId> =
            Effect::untrack(|| self.editor_tabs_in_layout_order())
                .into_iter()
                .map(|(id, _)| id)
                .collect();
        let next = order
            .iter()
            .position(|id| *id == source_tab_id)
            .and_then(|index| order.get(index + 1))
            .and_then(|id| self.editor_tab_of(*id));
        if let Some(next) = next {
            add_tab_child(next, preview);
            return;
        }

        if let Some(new_tab) = self.empty_group_beside(source_tab_id) {
            add_tab_child(new_tab, preview);
        }
    }

    /// Splits the tab group and returns the new one, which is empty and is to be filled at once.
    pub(crate) fn empty_group_beside(
        &self,
        group: EditorTabId,
    ) -> Option<RwSignal<EditorTabData>> {
        let before = self
            .editor_tabs
            .with_untracked(|editor_tabs| editor_tabs.keys().copied().collect_vec());
        if self.split(SplitDirection::Vertical, group).is_none() {
            tracing::warn!("no split could be made beside a tab group");
            return None;
        }
        let new_tab = self.editor_tabs.with_untracked(|editor_tabs| {
            editor_tabs
                .iter()
                .find(|(id, _)| !before.contains(id))
                .map(|(_, editor_tab)| *editor_tab)
        });
        let Some(new_tab) = new_tab else {
            tracing::warn!("the split has no tab group");
            return None;
        };
        // It has a copy of the tab in front of the group.
        let copies = new_tab
            .try_update(|editor_tab| {
                editor_tab.active = 0;
                std::mem::take(&mut editor_tab.children)
            })
            .unwrap_or_default();
        for (_, _, copy) in copies {
            match copy {
                EditorTabChild::Editor(editor_id) => self.remove_editor(editor_id),
                EditorTabChild::MarkdownPreview(id) => self.previews.remove(id),
                other => tracing::warn!("{other:?} was left out of a new split"),
            }
        }
        Some(new_tab)
    }
}

/// Adds `child` to the tab group after its active tab and brings it to the front.
pub(crate) fn add_tab_child(
    editor_tab: RwSignal<EditorTabData>,
    child: EditorTabChild,
) {
    editor_tab.update(|editor_tab| {
        let at = if editor_tab.children.is_empty() {
            0
        } else {
            editor_tab.active.min(editor_tab.children.len() - 1) + 1
        };
        editor_tab.children.insert(
            at,
            (
                editor_tab.scope.create_rw_signal(0),
                editor_tab.scope.create_rw_signal(Rect::ZERO),
                child,
            ),
        );
        editor_tab.active = at;
    });
}

/// What of a document tells the preview that its text changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextState {
    /// Whether the text has been read from the file.
    pub loaded: bool,
    /// The revision of the buffer.
    pub rev: u64,
    /// The length of the text in bytes.
    pub len: usize,
}

/// How long the preview waits before it renders the text in state `now`, having rendered it in
/// state `previous`: not at all for the first text and for the text that has just been read
/// from the file, [`REPARSE_DEBOUNCE`] after an edit. `None` when nothing changed.
pub(crate) fn reparse_delay(
    previous: Option<&TextState>,
    now: &TextState,
) -> Option<Duration> {
    match previous {
        None => Some(Duration::ZERO),
        Some(previous) if previous == now => None,
        Some(previous) if !previous.loaded && now.loaded => Some(Duration::ZERO),
        Some(_) => Some(REPARSE_DEBOUNCE),
    }
}

/// Where the editor of the source is: what the preview follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceView {
    /// The editor.
    pub editor: EditorId,
    /// The first line that shows, 0-based.
    pub top: usize,
}

/// The source line the preview scrolls to when the editor went from `previous` to `now`: the
/// top line of an editor it starts to follow and of one that scrolled. `None` when the editor
/// shows the same lines as before.
///
/// The cursor is followed through the scrolling it causes: an editor scrolls to keep its
/// cursor in view, and the preview goes with it. Following the cursor's line on its own made
/// the preview jump twice for one key, first to the cursor and then to the top line.
pub(crate) fn line_to_follow(
    previous: Option<&SourceView>,
    now: &SourceView,
) -> Option<usize> {
    match previous {
        Some(previous) if previous == now => None,
        _ => Some(now.top),
    }
}

/// The document `source` names: a file's document is opened if it is not, an untitled one is
/// there only while an editor has it.
fn source_doc(
    main_split: &MainSplitData,
    source: &MarkdownPreviewSource,
) -> Option<Rc<Doc>> {
    match source {
        MarkdownPreviewSource::File(path) => {
            Some(main_split.get_doc(path.clone(), None).0)
        }
        MarkdownPreviewSource::Scratch(name) => main_split
            .scratch_docs
            .with(|scratch_docs| scratch_docs.get(name).cloned()),
        MarkdownPreviewSource::Page(_) => None,
    }
}

/// The editor that shows `doc` in front of its tab group, the active one first. Tracked.
fn source_editor(main_split: &MainSplitData, doc: &Rc<Doc>) -> Option<EditorData> {
    let shows = |editor: &EditorData| {
        editor.doc_signal().with(|shown| Rc::ptr_eq(shown, doc))
    };
    if let Some(active) = main_split.active_editor.get()
        && shows(&active)
    {
        return Some(active);
    }
    let editor_tabs = main_split.editor_tabs.get();
    editor_tabs.values().find_map(|editor_tab| {
        let front = editor_tab.with(|editor_tab| {
            editor_tab
                .children
                .get(editor_tab.active)
                .map(|(_, _, child)| child.clone())
        });
        let Some(EditorTabChild::Editor(editor_id)) = front else {
            return None;
        };
        main_split.editors.editor(editor_id).filter(shows)
    })
}

/// Scrolls `editor` so that `line` is its first line.
fn scroll_editor_to_line(editor: &EditorData, line: usize, line_height: f64) {
    let line = line.min(editor.editor.last_line());
    let row = editor.editor.vline_of_line(line).get();
    let viewport = editor.viewport().get_untracked();
    editor
        .scroll_to()
        .set(Some(Vec2::new(viewport.x0, row as f64 * line_height)));
}

/// The view of a preview tab: a bar to find the way with, and the document or the page. The view
/// of what the tab shows is built again when a link leads to something else.
pub fn markdown_preview_view(
    main_split: MainSplitData,
    id: MarkdownPreviewId,
) -> impl View {
    let config = main_split.common.config;
    let Some(tab) = Effect::untrack(|| main_split.previews.tab(id)) else {
        tracing::error!("a preview tab is shown that is not there");
        return Empty::new().into_any();
    };
    let open_source = {
        let main_split = main_split.clone();
        move |path: PathBuf, line: Option<usize>| {
            main_split.open_beside_preview(id, path, line)
        }
    };
    let source = {
        let tab = tab.clone();
        Memo::new(move |_| tab.source())
    };
    let bar = {
        let pages = main_split.pages.clone();
        let main_split = main_split.clone();
        preview_bar(
            tab.clone(),
            pages,
            move || main_split.preview_title(id),
            open_source.clone(),
            config,
        )
    };
    let step = tab.clone();
    let content = Stack::new()
        .children_from(
            move || source.get(),
            move |source| match source {
                MarkdownPreviewSource::Page(route) => page_view(
                    route,
                    tab.clone(),
                    main_split.pages.clone(),
                    main_split.common.clone(),
                    link_handler(&main_split, id),
                    open_source.clone(),
                )
                .into_any(),
                source => document_view(main_split.clone(), id, tab.clone(), source)
                    .into_any(),
            },
        )
        .style(|s| {
            s.width_full()
                .min_height(0.0)
                .flex_grow(1.0f32)
                .flex_basis(0.0)
        });
    Stack::new()
        .children((bar, content))
        .on_event(listener::PointerDown, move |_, event| {
            let forward = match event.button {
                Some(PointerButton::X1) => false,
                Some(PointerButton::X2) => true,
                _ => return EventPropagation::Continue,
            };
            step.step(forward);
            EventPropagation::Stop
        })
        .style(move |s| {
            s.size_full().flex_col().background(
                config.with(|config| config.color(LapceColor::EDITOR_BACKGROUND)),
            )
        })
        .debug_name("Markdown Preview")
        .into_any()
}

/// Follows links of the preview `id`: in its tab, or in one of their own.
fn link_handler(
    main_split: &MainSplitData,
    id: MarkdownPreviewId,
) -> impl Fn(LinkTarget, bool) + Clone + 'static {
    let main_split = main_split.clone();
    move |target, apart| main_split.follow_preview_link(id, &target, apart)
}

/// The view of a Markdown document in the preview `id`.
fn document_view(
    main_split: MainSplitData,
    id: MarkdownPreviewId,
    tab: PreviewTab,
    source: MarkdownPreviewSource,
) -> impl View {
    let cx = Scope::current();
    let common = main_split.common.clone();
    let config = common.config;

    // The document can come later (an untitled one restored with the session) and is kept when
    // its editors close.
    let doc: RwSignal<Option<Rc<Doc>>> = cx.create_rw_signal(None);
    {
        let main_split = main_split.clone();
        let source = source.clone();
        Effect::new(move |_| {
            let Some(found) = source_doc(&main_split, &source) else {
                return;
            };
            let known = doc.with_untracked(|doc| {
                doc.as_ref().is_some_and(|doc| Rc::ptr_eq(doc, &found))
            });
            if !known {
                doc.set(Some(found));
            }
        });
    }

    let document = cx.create_rw_signal(Rc::new(markdown::parse("")));
    let render = move |doc: &Doc| {
        let text = doc.buffer.with_untracked(|buffer| buffer.to_string());
        document.set(Rc::new(markdown::parse(&text)));
    };
    let timer: RwSignal<Option<Timer>> = cx.create_rw_signal(None);
    Effect::new(move |previous: Option<Option<TextState>>| {
        let doc = doc.get()?;
        let (rev, len) = doc.buffer.with(|buffer| (buffer.rev(), buffer.len()));
        let now = TextState {
            loaded: doc.loaded.get(),
            rev,
            len,
        };
        let delay = reparse_delay(previous.flatten().as_ref(), &now);
        if let Some(delay) = delay {
            if let Some(earlier) = timer.get_untracked() {
                earlier.cancel();
            }
            if delay.is_zero() {
                timer.set(None);
                render(&doc);
            } else {
                let latest = Timer::after(delay, move || {
                    // The tab can have closed meanwhile.
                    if document.try_get_untracked().is_none() {
                        return;
                    }
                    render(&doc);
                });
                timer.set(Some(latest));
            }
        }
        Some(now)
    });

    let theme = Memo::new(move |_| config.with(|config| markdown_theme(config)));
    let callbacks = markdown_callbacks(
        cx,
        &common,
        source.base_dir().map(|dir| dir.to_path_buf()),
    );
    let callbacks = {
        let follow = link_handler(&main_split, id);
        let follow_apart = follow.clone();
        callbacks
            .on_link(move |target, _| follow(target, false))
            .on_link_apart(move |target, _| follow_apart(target, true))
    };
    let scroll = MarkdownScroll::new();

    // A line the preview could not scroll to before it was laid out.
    let pending_line: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    // Until when the editor's scrolling is the preview's own doing.
    let echo_until: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

    {
        let main_split = main_split.clone();
        let scroll = scroll.clone();
        let pending_line = pending_line.clone();
        let echo_until = echo_until.clone();
        Effect::new(move |previous: Option<Option<SourceView>>| {
            let doc = doc.get()?;
            let editor = source_editor(&main_split, &doc)?;
            let top = editor
                .screen_lines()
                .with(|lines| lines.lines.first().map(|line| line.line))?;
            let now = SourceView {
                editor: editor.id(),
                top,
            };
            let echo = echo_until
                .get()
                .is_some_and(|until| Instant::now() <= until);
            if !echo
                && let Some(line) = line_to_follow(previous.flatten().as_ref(), &now)
            {
                let scrolled = scroll.scroll_to_line(line);
                pending_line.set((!scrolled).then_some(line));
            }
            Some(now)
        });
    }
    {
        let main_split = main_split.clone();
        let scroll = scroll.clone();
        Effect::new(move |_| {
            let Some(line) = scroll.user_scrolled_line() else {
                return;
            };
            let Some(doc) = doc.get_untracked() else {
                return;
            };
            let Some(editor) = Effect::untrack(|| source_editor(&main_split, &doc))
            else {
                return;
            };
            echo_until.set(Some(Instant::now() + SCROLL_ECHO_GUARD));
            let line_height =
                config.with_untracked(|config| config.editor.line_height() as f64);
            scroll_editor_to_line(&editor, line, line_height);
        });
    }
    // After the effect above, whose first line is not where a link leads.
    follow_history(&tab, source, &scroll, {
        let pending_line = pending_line.clone();
        move || pending_line.set(None)
    });

    let preview = markdown_view_with_scroll(
        move || document.get(),
        move || theme.get(),
        callbacks,
        scroll.clone(),
    );
    Stack::new()
        // Out of the flow: the document's height must not become the tab's.
        .children((preview.into_view().style(|s| s.absolute().size_full()),))
        .on_event_cont(listener::LayoutChanged, move |_, _| {
            if let Some(line) = pending_line.get()
                && scroll.scroll_to_line(line)
            {
                pending_line.set(None);
            }
        })
        .style(|s| s.size_full())
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use app_types::{doc::DocContent, markdown_preview::MarkdownPreviewSource};
    use floem::views::editor::id::EditorId;
    use language::language::LapceLanguage;
    use rpc::buffer::BufferId;

    use super::{
        REPARSE_DEBOUNCE, SourceView, TextState, line_to_follow, preview_source,
        reparse_delay,
    };

    fn file(path: &str) -> DocContent {
        DocContent::File {
            path: PathBuf::from(path),
            read_only: false,
        }
    }

    #[test]
    fn a_markdown_file_has_a_preview_source_by_extension_or_language() {
        for path in ["/w/a.md", "/w/a.markdown", "/w/a.mdx", "/w/A.MD"] {
            assert_eq!(
                preview_source(&file(path), LapceLanguage::PlainText),
                Some(MarkdownPreviewSource::File(PathBuf::from(path))),
                "{path}"
            );
        }
        assert_eq!(
            preview_source(&file("/w/a.txt"), LapceLanguage::PlainText),
            None
        );
        assert_eq!(preview_source(&file("/w/a.rs"), LapceLanguage::Rust), None);
        // A file whose language was set to Markdown.
        assert_eq!(
            preview_source(&file("/w/README"), LapceLanguage::Markdown),
            Some(MarkdownPreviewSource::File(PathBuf::from("/w/README")))
        );
    }

    #[test]
    fn an_untitled_document_has_a_preview_source_when_its_language_is_markdown() {
        let scratch = DocContent::Scratch {
            id: BufferId::next(),
            name: "Untitled-1".to_string(),
        };
        assert_eq!(preview_source(&scratch, LapceLanguage::PlainText), None);
        assert_eq!(
            preview_source(&scratch, LapceLanguage::Markdown),
            Some(MarkdownPreviewSource::Scratch("Untitled-1".to_string()))
        );
        assert_eq!(
            preview_source(&DocContent::Local, LapceLanguage::Markdown),
            None
        );
    }

    #[test]
    fn the_first_text_is_rendered_at_once_and_an_edit_after_the_debounce() {
        let empty = TextState {
            loaded: false,
            rev: 0,
            len: 0,
        };
        let read = TextState {
            loaded: true,
            rev: 1,
            len: 20,
        };
        let edited = TextState {
            loaded: true,
            rev: 2,
            len: 21,
        };
        assert_eq!(reparse_delay(None, &empty), Some(Duration::ZERO));
        assert_eq!(reparse_delay(Some(&empty), &empty), None);
        assert_eq!(reparse_delay(Some(&empty), &read), Some(Duration::ZERO));
        assert_eq!(reparse_delay(Some(&read), &read), None);
        assert_eq!(reparse_delay(Some(&read), &edited), Some(REPARSE_DEBOUNCE));
        assert!(REPARSE_DEBOUNCE >= Duration::from_millis(100));
        assert!(REPARSE_DEBOUNCE <= Duration::from_millis(150));
    }

    #[test]
    fn the_preview_follows_the_top_line_of_its_editor() {
        let editor = EditorId::next();
        let at = |top| SourceView { editor, top };
        assert_eq!(line_to_follow(None, &at(3)), Some(3));
        assert_eq!(line_to_follow(Some(&at(3)), &at(3)), None);
        assert_eq!(line_to_follow(Some(&at(3)), &at(5)), Some(5));
        // Another editor of the document is followed from where it is.
        let other = SourceView {
            editor: EditorId::next(),
            top: 3,
        };
        assert_eq!(line_to_follow(Some(&at(3)), &other), Some(3));
    }
}
