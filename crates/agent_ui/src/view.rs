//! The floem views of the agent panel.
//!
//! # Accessible names
//!
//! UI tests find the panel's parts through the accessibility tree:
//!
//! | Node | Role | Name |
//! |---|---|---|
//! | whole panel | `Group` | `Agent Panel` |
//! | state of the thread | `Label` (value) | `Not started`, `Not loaded`, `Starting…`, `Ready`, `Working…`, `Waiting for you`, `Stopping…`, `Failed`, `Stopped` |
//! | what to do without a bridge | `Group` | `No Bridge`, with the buttons `Copy Bridge Settings` and `Open Settings File` |
//! | context usage | `ProgressIndicator` | for example `Context: 12,000 / 200,000 tokens (6%)` |
//! | use of the account | `ProgressIndicator` | for example `Weekly limit: 72%, resets in 18h31m` |
//! | what the thread runs with | `Button` | `Mode: Ask`, `Model: Opus`, `Effort: High` |
//! | the choices of one of them | `ListBox` | `Mode`, `Model`, `Effort`, `Account`; its options are `ListBoxOption` |
//! | buttons | `Button` | `New Thread`, `New Thread With Account`, `Send`, `Stop`, `Retry`, `Load Thread`, `Jump to Latest`, `Copy Message`, `Copy Your Message`, `Copy Whole Answer`, `Edit Message` |
//! | transcript | `ScrollView` | `Transcript` |
//! | entries | `Group` | `User message`, `Agent message`, `Thought`, `Plan`, `Question`, `Error`, `Turn ended: <reason>` |
//! | tool call card | `Group` | `<title> (<status>)`, for example `Run tests (completed)` |
//! | tool call header (toggles the details) | `Button` | `<title>` |
//! | file location / diff in a tool call | `Button` | `Open <path>` / `Open diff <path>` |
//! | steps of a finished turn | `Button` | `3 steps` |
//! | neighbouring reads | `Group`, `Button` | `2 files read, 1 search` |
//! | output of a command | `ScrollView` | `Output` |
//! | changed lines of an edit | `Group` | `Diff` |
//! | files a turn has changed | `Group` | `2 files changed`; its buttons are `Changes of <path>` and `Open <path>` |
//! | an earlier message is edited | `Group` | `Editing a message`, ended by the button `Cancel Edit` |
//! | background tasks | `Group` | `Background`, opened by the button `Background: 1 subagent, 2 commands` |
//! | one of them | `Button` | `Show <title>`, `Stop <title>` |
//! | plan of the running turn | `Group` | `Plan of the turn`, opened by the button `Current: <entry>` |
//! | what was not done | `Group` | `Notice`, closed by the button `Dismiss` |
//! | permission option | `Button` | the option's name, for example `Yes`, and `Cancel` |
//! | answered permission | `Label` (value) | `Allowed: <name>`, `Rejected: <name>`, `Permission request cancelled` |
//! | option of a question | `Button` | its label |
//! | the list of threads | `ScrollView` | `Threads`, opened by the button `Show Threads` |
//! | a thread in it | `Group` | `<title> (<status>)`: `idle`, `unread`, `working`, `waiting`, `failed` |
//! | its buttons | `Button` | `<title>`, `Rename <title>`, `Archive <title>` |
//! | the end of a question | `Button` | `Submit`, `Cancel` |
//!
//! # The modules
//!
//! `header`, `no_bridge`, `banner`, `transcript`, `thread_menu`, `bars`, `edit_bar` and `input_area` are the parts
//! from top to bottom, `picker` is shown over the transcript, and each kind of entry has its module.
//! None of them knows another one; what they share is in `context`
//! and `parts`.

mod banner;
mod bars;
mod changes;
mod column;
mod context;
mod context_bar;
mod default_input;
mod diff;
mod edit_bar;
mod header;
mod icons;
mod images;
mod input_area;
mod messages;
mod no_bridge;
mod output;
mod parts;
mod permission;
mod picker;
mod question;
mod queue;
mod quota;
mod rows;
mod steps;
mod subagent;
mod suggestions;
mod thread_menu;
mod tool_call;
mod toolbar;
mod transcript;

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    event::listener,
    prelude::{KeyEvent, KeyboardEvent},
    ui_events::keyboard::{Key, NamedKey},
    views::{Decorators, Stack},
};

pub use self::context::{
    AgentPanelConfig, BridgeHelp, CopyText, HighlightCode, MarkdownArgs,
    MarkdownRenderer, MessageKind, OpenDiff, OpenPath,
};
pub use self::thread_menu::thread_age;
use self::{
    banner::banner,
    bars::bars,
    context::Cx,
    default_input::{default_input, default_title_input},
    edit_bar::edit_bar,
    header::header,
    input_area::input_area,
    no_bridge::no_bridge,
    picker::picker,
    suggestions::suggestions,
    thread_menu::thread_menu,
    transcript::{item_view, transcript},
};
use crate::panel::AgentPanelData;

/// Builds the agent panel for `data`.
///
/// The view fills its parent. It installs the input of `config` (or the
/// default input) in `data`, which reads the message from it.
pub fn agent_panel(data: AgentPanelData, config: AgentPanelConfig) -> impl IntoView {
    let AgentPanelConfig {
        theme,
        input,
        title_input,
        render_markdown,
        open_path,
        open_diff,
        highlight,
        copy,
        bridge_help,
    } = config;
    let input = input.unwrap_or_else(|| default_input(&data, theme.clone()));
    data.set_input(input.clone());
    let title_input =
        title_input.unwrap_or_else(|| default_title_input(&data, theme.clone()));
    data.set_title_input(title_input.clone());
    let cx = Cx {
        data: data.clone(),
        theme: theme.clone(),
        render_markdown,
        open_path,
        open_diff,
        highlight,
        copy,
        item: item_view,
        is_nested: false,
    };

    let content = Stack::new()
        .children((
            transcript(&cx),
            thread_menu(&cx, title_input),
            suggestions(&cx),
            picker(&cx),
        ))
        .style(|s| {
            s.flex_col()
                .width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
        });
    let keys = data.clone();
    Stack::vertical()
        .children((
            header(&cx),
            no_bridge(&cx, bridge_help),
            banner(&cx),
            content,
            bars(&cx),
            edit_bar(&cx),
            input_area(&cx, input),
        ))
        .accessible_role(Role::Group)
        .accessible_label("Agent Panel")
        .on_event(listener::KeyDown, move |_, event: &KeyEvent| {
            let KeyEvent {
                event: KeyboardEvent { key, .. },
                ..
            } = event;
            if matches!(key, Key::Named(NamedKey::Escape)) && keys.on_escape() {
                floem::event::EventPropagation::Stop
            } else {
                floem::event::EventPropagation::Continue
            }
        })
        .style(move |s| {
            let theme = theme();
            s.flex_col()
                .size_full()
                .min_height(0.0)
                .min_width(0.0)
                .background(theme.panel_background)
                .color(theme.text)
                .font_size(theme.font_size)
                .apply_opt(theme.font_family.clone(), |s, family| {
                    s.font_family(family)
                })
        })
}
