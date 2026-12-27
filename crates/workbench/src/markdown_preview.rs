//! The Markdown preview: an editor tab that shows a Markdown document rendered, follows the
//! document's buffer while it is edited and scrolls with its editor.
//!
//! The tab is [`EditorTabChild::MarkdownPreview`], bound to its document by a
//! [`MarkdownPreviewSource`]. The rendering is `markdown_view`'s; what it needs from the
//! application comes from [`crate::markdown_host`].

use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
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
    event::listener,
    kurbo::{Rect, Vec2},
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate,
        SignalWith,
    },
    views::{
        Decorators, Stack,
        editor::{core::buffer::rope_text::RopeText, id::EditorId},
    },
};
use language::language::LapceLanguage;
use markdown_view::{MarkdownScroll, markdown_view_with_scroll};
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};

use crate::{
    editor_tab::{EditorTabChildViewInfo, EditorTabData},
    main_split::MainSplitData,
    markdown_host::{markdown_callbacks, markdown_theme},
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
        MarkdownPreviewSource::Scratch(_) => false,
    };
    (by_extension || language == LapceLanguage::Markdown).then_some(source)
}

/// The icon and the title of a preview's tab.
pub(crate) fn tab_view_info(
    source: MarkdownPreviewSource,
    config: ReadSignal<Arc<LapceConfig>>,
) -> Memo<EditorTabChildViewInfo> {
    Memo::new(move |_| {
        let config = config.get();
        EditorTabChildViewInfo {
            icon: config.ui_svg(LapceIcons::OPEN_PREVIEW),
            color: Some(config.color(LapceColor::LAPCE_ICON_ACTIVE)),
            name: source.title(),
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
        let doc = editor.doc();
        let content = doc.content.get_untracked();
        let language = doc.syntax().with_untracked(|syntax| syntax.language);
        let Some(source) = preview_source(&content, language) else {
            tracing::debug!(
                "the active editor shows no markdown document ({language:?}), no preview is opened"
            );
            return;
        };
        self.previews.wanted(&source);
        if let Some(existing) = self.markdown_preview_of(&source) {
            self.focus_child(&existing);
            return;
        }
        let Some(source_tab_id) = self.active_editor_tab.get_untracked() else {
            return;
        };
        let child =
            EditorTabChild::MarkdownPreview(MarkdownPreviewId::next(), source);
        if to_the_side {
            self.add_markdown_preview_to_the_side(source_tab_id, child);
        } else if let Some(editor_tab) = self.editor_tab_of(source_tab_id) {
            add_tab_child(editor_tab, child);
        }
    }

    /// The open preview of `source`, if there is one.
    fn markdown_preview_of(
        &self,
        source: &MarkdownPreviewSource,
    ) -> Option<EditorTabChild> {
        self.editor_tabs.with_untracked(|editor_tabs| {
            editor_tabs.values().find_map(|editor_tab| {
                editor_tab.with_untracked(|editor_tab| {
                    editor_tab.children.iter().find_map(|(_, _, child)| {
                        matches!(child, EditorTabChild::MarkdownPreview(_, of) if of == source)
                            .then(|| child.clone())
                    })
                })
            })
        })
    }

    fn editor_tab_of(&self, id: EditorTabId) -> Option<RwSignal<EditorTabData>> {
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

        // A split shows a copy of the group's active tab, the source's editor, which the
        // preview then takes the place of.
        if self
            .split(SplitDirection::Vertical, source_tab_id)
            .is_none()
        {
            tracing::warn!("no split could be made for the markdown preview");
            return;
        }
        let new_tab = self.editor_tabs.with_untracked(|editor_tabs| {
            editor_tabs
                .iter()
                .find(|(id, _)| !order.contains(id))
                .map(|(_, editor_tab)| *editor_tab)
        });
        let Some(new_tab) = new_tab else {
            tracing::warn!("the split for the markdown preview has no tab group");
            return;
        };
        let copies: Vec<EditorTabChild> = new_tab.with_untracked(|editor_tab| {
            editor_tab
                .children
                .iter()
                .map(|(_, _, child)| child.clone())
                .collect()
        });
        new_tab.update(|editor_tab| {
            editor_tab.children.clear();
            editor_tab.active = 0;
        });
        add_tab_child(new_tab, preview);
        for copy in copies {
            match copy {
                EditorTabChild::Editor(editor_id) => self.remove_editor(editor_id),
                other => {
                    // The active editor's group has an editor in front.
                    tracing::warn!(
                        "the markdown preview took the place of {other:?} in its new split"
                    );
                }
            }
        }
    }
}

/// Adds `child` to the tab group after its active tab and brings it to the front.
fn add_tab_child(editor_tab: RwSignal<EditorTabData>, child: EditorTabChild) {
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

/// The view of a Markdown preview tab.
pub fn markdown_preview_view(
    main_split: MainSplitData,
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
        .style(move |s| {
            s.size_full().background(
                config.with(|config| config.color(LapceColor::EDITOR_BACKGROUND)),
            )
        })
        .debug_name("Markdown Preview")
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
