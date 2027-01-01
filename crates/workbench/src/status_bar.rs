//! The status bar: on the left the switch of the bottom panel, the errors and what a language server is at,
//! on the right the cursor, the indent, the line ending and the language of the open file.

use document::LineEnding;
use document_view::FileStatus;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    status_bar::StatusBar,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, App, Context, Entity, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled,
    TestSupportExt, div, px,
};
use language::{LANGUAGES, Language};
use lsp::ServerWork;
use window::{TabKind, WindowState};

use crate::Workbench;
use crate::actions::{ShowProblems, ToggleBottom};

const HEIGHT: Pixels = px(28.);

/// A longer text of what a language server is at is cut.
const WORK_WIDTH: Pixels = px(220.);

impl Workbench {
    pub(crate) fn status_bar(
        &self,
        file: Option<FileStatus>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let bottom = Button::new("toggle-bottom")
            .ghost()
            .xsmall()
            .icon(IconName::PanelBottom)
            .selected(data.is_bottom_seen(cx))
            .tooltip("Terminal")
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(ToggleBottom), cx);
            });

        StatusBar::new()
            .h(HEIGHT)
            .py_0()
            .when(data.offers_terminals(), |bar| bar.left(bottom))
            .left(problems(&self.state, cx))
            .when_some(data.server_works(cx).first(), |bar, work| {
                bar.left(server_work(work, data.server_works(cx).len(), cx))
            })
            .map(|bar| match (file, data.active_tab().map(|tab| tab.kind)) {
                (Some(file), Some(TabKind::File)) => bar
                    .right(words(
                        "cursor",
                        format!("Ln {}, Col {}", file.line, file.column),
                    ))
                    .right(words("indent", file.indent.clone()))
                    .right(line_ending(&file, &self.state))
                    .right(language_of(&file, &self.state)),
                (_, Some(TabKind::Diff)) => bar.right("Diff vs. HEAD"),
                (_, Some(TabKind::Edit(_))) => bar.right("Change by Claude"),
                // A page has neither a cursor nor a language.
                _ => bar,
            })
    }
}

/// What a language server is at, without anything that moves by itself. More works are only counted.
fn server_work(
    work: &ServerWork,
    count: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let mut text = work.title.clone();
    if let Some(percent) = work.percent {
        text = format!("{text} {percent} %");
    }
    if let Some(message) = &work.message {
        text = format!("{text} {message}");
    }
    if count > 1 {
        text = format!("{text} (+{})", count - 1);
    }
    let whole = SharedString::from(text);
    let tip = format!("A language server is at work: {whole}");
    div()
        .id("server-work")
        .test_support()
        .role(Role::Label)
        .aria_label(whole.clone())
        .max_w(WORK_WIDTH)
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(whole)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

/// A plain text of the bar, which a screen reader finds too.
fn words(id: &'static str, text: String) -> impl IntoElement {
    let label = text.clone();
    let place = div().id(id).test_support().role(Role::Label);
    place.aria_label(label).child(text)
}

/// How the lines of the open file end, and a menu that changes it.
fn line_ending(file: &FileStatus, state: &Entity<WindowState>) -> impl IntoElement {
    let name = |ending| match ending {
        LineEnding::Lf => "LF",
        LineEnding::Crlf => "CRLF",
        LineEnding::Mixed => "LF and CRLF",
    };
    let (now, state) = (file.ending, state.clone());
    Button::new("line-ending")
        .ghost()
        .xsmall()
        .label(name(now))
        .disabled(file.is_read_only)
        .tooltip("Change how the lines of the file end")
        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
            let endings = [LineEnding::Lf, LineEnding::Crlf];
            endings.into_iter().fold(menu, |menu, ending| {
                let state = state.clone();
                let item = PopupMenuItem::new(name(ending)).checked(ending == now);
                menu.item(item.on_click(move |_, _, cx| {
                    state.update(cx, |it, cx| it.set_line_ending(ending, cx));
                }))
            })
        })
}

/// The language of the open file, and a menu with all of them.
fn language_of(file: &FileStatus, state: &Entity<WindowState>) -> impl IntoElement {
    let (now, state) = (file.language, state.clone());
    Button::new("language")
        .ghost()
        .xsmall()
        .label(now.name)
        .tooltip("Choose the language of the file")
        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
            let all = std::iter::once(Language::PLAIN).chain(LANGUAGES);
            all.fold(menu.scrollable(true), |menu, language| {
                let state = state.clone();
                let item = PopupMenuItem::new(language.name);
                let item = item.checked(language == now);
                menu.item(item.on_click(move |_, _, cx| {
                    state.update(cx, |it, cx| it.set_language(language, cx));
                }))
            })
        })
}

/// The errors and warnings in the code, and with them the problems of the application itself. All
/// of it opens Problems. Without a language server only the application is left, and then it is
/// there without a problem too.
fn problems(state: &Entity<WindowState>, cx: &App) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let theme = cx.theme();
    let (errors, warnings) = data
        .code_problems(cx)
        .map_or((0, 0), |it| (it.errors, it.warnings));
    let of_app = data.diagnostics().problems().len();
    let has_code = data.offers_servers();
    let count = |icon: IconName, count: usize, color: Hsla| {
        h_flex()
            .gap_1()
            .when(count > 0, |this| this.text_color(color))
            .child(Icon::new(icon).xsmall())
            .child(count.to_string())
    };

    h_flex()
        .id("problems")
        .test_support()
        .gap_2()
        .px_1()
        .rounded(theme.radius)
        .cursor_pointer()
        .hover(|this| this.bg(theme.secondary_hover))
        .when(has_code, |this| {
            this.child(count(IconName::CircleX, errors, theme.danger))
                .child(count(IconName::TriangleAlert, warnings, theme.warning))
        })
        .when(of_app > 0 || !has_code, |this| {
            this.child(count(IconName::Bug, of_app, theme.danger))
        })
        .tooltip(|window, cx| Tooltip::new("Show the problems").build(window, cx))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowProblems), cx))
}
