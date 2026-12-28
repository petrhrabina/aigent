//! A page of the project in a preview tab: what the bridge makes of its source, drawn again when
//! the source changes.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use app_types::{alert::AlertButton, markdown_preview::MarkdownPreviewSource};
use bridge::docs::{Audience, Page, Problem};
use command::{InternalCommand, LapceWorkbenchCommand};
use common::CommonData;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalTrack,
        SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style},
    unit::UnitExt,
    views::{Decorators, Label, Scroll, Stack},
};
use markdown::{Action, Document, LinkTarget};
use markdown_view::{ActionReply, MarkdownScroll, markdown_view_with_scroll};
use settings::{LapceConfig, color::LapceColor};
use ui::widgets::Does;

use crate::{
    alert::wrapped,
    markdown_host::{markdown_callbacks, markdown_theme},
    pages::{PagesData, Trouble, blocks::document},
    preview_state::{PreviewTab, follow_history},
};

/// How far the page is.
#[derive(Clone, PartialEq)]
enum Load {
    Loading,
    Done,
    Failed(Trouble),
}

/// What the view shows, all signals of its scope.
#[derive(Clone, Copy)]
struct Shown {
    document: RwSignal<Rc<Document>>,
    /// The page the document is of, and for whom.
    page: RwSignal<Option<(Audience, Rc<Page>)>>,
    problems: RwSignal<Vec<Problem>>,
    load: RwSignal<Load>,
    /// How many times the bridge had ended when the page came.
    bridge_ended: RwSignal<u32>,
}

impl Shown {
    fn new(cx: Scope) -> Self {
        Self {
            document: cx.create_rw_signal(Rc::new(markdown::parse(""))),
            page: cx.create_rw_signal(None),
            problems: cx.create_rw_signal(Vec::new()),
            load: cx.create_rw_signal(Load::Loading),
            bridge_ended: cx.create_rw_signal(0),
        }
    }

    fn show(&self, audience: Audience, page: &Rc<Page>) {
        let is_shown = self.page.with_untracked(|shown| {
            shown
                .as_ref()
                .is_some_and(|(whose, shown)| *whose == audience && shown == page)
        });
        if !is_shown {
            self.document.set(Rc::new(document(page, audience)));
            self.page.set(Some((audience, page.clone())));
        }
    }

    /// Takes away a page made for others than `audience`.
    fn keep_only(&self, audience: Audience) {
        let is_of_others = self.page.with_untracked(|shown| {
            shown.as_ref().is_some_and(|(whose, _)| *whose != audience)
        });
        if is_of_others {
            self.document.set(Rc::new(markdown::parse("")));
            self.page.set(None);
        }
    }
}

/// The view of the page with `route` in `tab`. `on_link` follows a link, with `true` in a tab of
/// its own; `open_source` opens a file at a line counted from 0.
pub(crate) fn page_view(
    route: String,
    tab: PreviewTab,
    pages: PagesData,
    common: Rc<CommonData>,
    on_link: impl Fn(LinkTarget, bool) + Clone + 'static,
    open_source: impl Fn(PathBuf, Option<usize>) + Clone + 'static,
) -> impl View {
    let cx = Scope::current();
    let config = common.config;
    let shown = Shown::new(cx);
    // The links in it are told by the list.
    pages.need_list();
    follow_page(&route, &tab, &pages, shown);

    let base_dir = pages
        .source_of(&route)
        .and_then(|source| Some(source.parent()?.to_path_buf()));
    let callbacks = {
        let on_link_apart = on_link.clone();
        let pages = pages.clone();
        let common = common.clone();
        markdown_callbacks(cx, &common.clone(), base_dir)
            .on_link(move |target, _| on_link(target, false))
            .on_link_apart(move |target, _| on_link_apart(target, true))
            .on_action(move |action, reply| {
                run_action(&pages, &common, action, reply)
            })
    };
    let theme = Memo::new(move |_| config.with(|config| markdown_theme(config)));
    let scroll = MarkdownScroll::new();
    follow_history(
        &tab,
        MarkdownPreviewSource::Page(route.clone()),
        &scroll,
        || {},
    );
    let content = markdown_view_with_scroll(
        move || shown.document.get(),
        move || theme.get(),
        callbacks,
        scroll,
    );
    let notice = {
        let pages = pages.clone();
        Memo::new(move |_| notice_of(shown, &pages))
    };
    let has_page = Memo::new(move |_| shown.page.with(|page| page.is_some()));
    let reloads = tab.reloads;
    let page_source = {
        let open_source = open_source.clone();
        move || {
            if let Some(path) = pages.source_of(&route) {
                open_source(path, None);
            }
        }
    };
    Stack::new()
        .children((
            Scroll::new(
                Stack::new()
                    .children_from(
                        move || notice.get(),
                        move |notice| {
                            notice_view(
                                notice,
                                &common,
                                reloads,
                                open_source.clone(),
                                page_source.clone(),
                            )
                        },
                    )
                    .style(|s| s.width_full()),
            )
            // It scrolls in a low window, and leaves some of the page to see.
            .style(move |s| {
                s.width_full()
                    .flex_shrink(0.0f32)
                    .max_height(if has_page.get() { 60.pct() } else { 100.pct() })
            }),
            // Out of the flow: the document's height must not become the tab's.
            Stack::new()
                .children((content.into_view().style(|s| s.absolute().size_full()),))
                .style(|s| {
                    s.width_full()
                        .flex_grow(1.0f32)
                        .flex_basis(0.0)
                        .min_height(0.0)
                }),
        ))
        .style(|s| s.size_full().flex_col())
        .debug_name("Page")
}

/// Asks for the page now, and again when it or what it depends on changes. What came last without
/// a problem stays until something better comes.
fn follow_page(route: &str, tab: &PreviewTab, pages: &PagesData, shown: Shown) {
    let route = route.to_string();
    let changes = {
        let pages = pages.clone();
        let route = route.clone();
        Memo::new(move |_| pages.changes_of(&route))
    };
    let (audience, reloads) = (tab.audience, tab.reloads);
    let (seen, pages) = (tab.seen.clone(), pages.clone());
    let last_asked = Rc::new(Cell::new(0u64));
    Effect::new(move |_| {
        let audience = audience.get();
        changes.track();
        reloads.track();
        pages.track_settings();

        let number = last_asked.get() + 1;
        last_asked.set(number);
        let key = (route.clone(), audience);
        if let Some(page) = seen.borrow().get(&key) {
            shown.show(audience, page);
        }
        shown.load.set(Load::Loading);
        let (seen, last_asked) = (seen.clone(), last_asked.clone());
        let ended = {
            let pages = pages.clone();
            move || Effect::untrack(|| pages.bridge_ended())
        };
        pages.render(&route, audience, move |answer| {
            // Another question is on its way, or the tab shows something else.
            if last_asked.get() != number || shown.load.try_get_untracked().is_none()
            {
                return;
            }
            match answer {
                Ok(page) => {
                    shown.problems.set(page.problems.clone());
                    shown.bridge_ended.set(ended());
                    if page.blocks.is_empty() && !page.problems.is_empty() {
                        shown.keep_only(audience);
                    } else {
                        let page = Rc::new(page);
                        shown.show(audience, &page);
                        seen.borrow_mut().insert(key, page);
                    }
                    shown.load.set(Load::Done);
                }
                Err(trouble) => {
                    shown.keep_only(audience);
                    shown.load.set(Load::Failed(trouble));
                }
            }
        });
    });
}

/// What is said above the page.
#[derive(Clone, PartialEq)]
enum Notice {
    Nothing,
    Loading,
    Trouble(Trouble),
    /// The bridge has ended since the page came.
    BridgeEnded,
    /// Whether an older version of the page shows under them.
    Problems(Vec<Problem>, bool),
}

fn notice_of(shown: Shown, pages: &PagesData) -> Notice {
    let has_page = shown.page.with(|page| page.is_some());
    match shown.load.get() {
        Load::Failed(trouble) => Notice::Trouble(trouble),
        // Also when the page that shows is of a bridge that has ended: this starts the next one.
        Load::Loading
            if !has_page || pages.bridge_ended() != shown.bridge_ended.get() =>
        {
            Notice::Loading
        }
        _ => {
            let problems = shown.problems.get();
            if !problems.is_empty() {
                let is_older = shown.page.with(|page| {
                    page.as_ref()
                        .is_some_and(|(_, page)| page.problems != problems)
                });
                Notice::Problems(problems, is_older)
            } else if has_page && pages.bridge_ended() != shown.bridge_ended.get() {
                Notice::BridgeEnded
            } else {
                Notice::Nothing
            }
        }
    }
}

fn notice_view(
    notice: Notice,
    common: &Rc<CommonData>,
    reloads: RwSignal<u64>,
    open_source: impl Fn(PathBuf, Option<usize>) + Clone + 'static,
    open_page_source: impl Fn() + Clone + 'static,
) -> AnyView {
    let config = common.config;
    let reload = move || reloads.update(|reloads| *reloads += 1);
    let again = move || {
        text_button("Try Again", "Load the page again", reload, config).into_any()
    };
    match notice {
        Notice::Nothing => Stack::new().style(|s| s.hide()).into_any(),
        Notice::Loading => message(
            "Loading the page\u{2026}",
            String::new(),
            Vec::new(),
            config,
        ),
        Notice::Trouble(trouble) => {
            let mut buttons = match trouble {
                Trouble::NotSetUp => {
                    let command = common.workbench_command;
                    vec![
                        text_button(
                            "Open Settings File",
                            "Open the file where the bridge is set up",
                            move || {
                                command.send(LapceWorkbenchCommand::OpenSettingsFile)
                            },
                            config,
                        )
                        .into_any(),
                    ]
                }
                _ => vec![again()],
            };
            buttons.push(
                text_button(
                    "Open Source",
                    "Open the file the page is made from",
                    open_page_source,
                    config,
                )
                .into_any(),
            );
            message(trouble.title(), trouble.advice(), buttons, config)
        }
        Notice::BridgeEnded => message(
            "The bridge has ended",
            "The page does not change with its source any more. Loading it again \
             starts the bridge."
                .to_string(),
            vec![again()],
            config,
        ),
        Notice::Problems(problems, is_older) => {
            let title = if is_older {
                "The page has problems, this is how it was before them"
            } else {
                "The page has problems"
            };
            let lines = problems
                .into_iter()
                .map(|problem| {
                    problem_view(problem, open_source.clone(), config).into_any()
                })
                .collect();
            message(title, String::new(), lines, config)
        }
    }
}

/// A line with a problem, which opens the source where it is.
fn problem_view(
    problem: Problem,
    open_source: impl Fn(PathBuf, Option<usize>) + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let name = problem
        .source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let place = match problem.line {
        Some(line) => format!("{name}:{line}"),
        None => name.into_owned(),
    };
    // Counted from 1.
    let line = problem.line.map(|line| line.saturating_sub(1) as usize);
    let name = place.clone();
    let source = problem.source;
    Stack::horizontal()
        .children((
            Label::new(move || place.clone())
                .on_click(move |_| open_source(source.clone(), line))
                .semantics(move |node| {
                    node.set_role(Role::Link);
                    node.set_label(name.clone());
                })
                .style(move |s| {
                    s.color(config.get().color(LapceColor::EDITOR_LINK))
                        .cursor(CursorStyle::Pointer)
                        .flex_shrink(0.0f32)
                        .selectable(false)
                }),
            Label::new(move || problem.message.clone())
                .style(|s| wrapped(s).min_width(0.0).flex_grow(1.0f32)),
        ))
        .style(|s| s.width_full().gap(8.0))
}

/// A box with a title, a text and what can be done.
fn message(
    title: &'static str,
    text: String,
    actions: Vec<AnyView>,
    config: ReadSignal<Arc<LapceConfig>>,
) -> AnyView {
    let has_text = !text.is_empty();
    let has_lines = !has_text;
    Stack::new()
        .children((
            Label::new(move || title).style(|s| wrapped(s).width_full().font_bold()),
            Label::new(move || text.clone()).style(move |s| {
                wrapped(s).width_full().apply_if(!has_text, |s| s.hide())
            }),
            Stack::new().children(actions).style(move |s: Style| {
                s.width_full()
                    .gap(6.0)
                    .apply_if(has_lines, |s| s.flex_col())
            }),
        ))
        .style(move |s| {
            let config = config.get();
            s.flex_col()
                .width_full()
                .gap(6.0)
                .padding(12.0)
                .line_height(1.5)
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::PANEL_BACKGROUND))
        })
        .accessible_role(Role::Status)
        .into_any()
}

pub(crate) fn text_button(
    label: &'static str,
    does: &'static str,
    on_click: impl Fn() + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    Label::new(move || label)
        .on_click(move |_| on_click())
        .semantics(move |node| {
            node.set_role(Role::Button);
            node.set_label(label);
        })
        .does(move || does, config)
        .style(move |s| {
            let config = config.get();
            s.padding_horiz(10.0)
                .padding_vert(2.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .selectable(false)
                .cursor(CursorStyle::Pointer)
                .hover(|s| {
                    s.background(config.color(LapceColor::PANEL_HOVERED_BACKGROUND))
                })
        })
}

/// Does what a button of a page asks for, after its question when it has one.
fn run_action(
    pages: &PagesData,
    common: &CommonData,
    action: &Action,
    reply: ActionReply,
) {
    let run = {
        let pages = pages.clone();
        let action = action.clone();
        move |reply: ActionReply| {
            pages.act(&action.method, &action.params, move |answer| {
                reply.finish(answer)
            })
        }
    };
    let Some(question) = &action.confirm else {
        return run(reply);
    };
    let internal_command = common.internal_command;
    // It goes with the question, which frees the button when the answer is no.
    let reply = RefCell::new(Some(reply));
    internal_command.send(InternalCommand::ShowAlert {
        title: question.clone(),
        msg: String::new(),
        buttons: vec![AlertButton {
            text: action.label.clone(),
            action: Rc::new(move || {
                internal_command.send(InternalCommand::HideAlert);
                if let Some(reply) = reply.take() {
                    run(reply);
                }
            }),
        }],
    });
}
