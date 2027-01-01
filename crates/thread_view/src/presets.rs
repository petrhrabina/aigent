//! The presets of the user in place of the menus with the options of Claude: a button for each, and what
//! holds now.

use crate::state::change;
use gpui_kit::component::{
    ActiveTheme, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, assets, div,
};
use thread::{
    Chat, ChatOption, Mode, Preset, ThreadId, choices_of, mode_of, selected_preset,
};
use window::WindowState;

use crate::item::does;
use crate::names::{effort_name, model_name};

/// They go on in the next row where they do not fit.
pub(crate) fn buttons(
    state: &Entity<WindowState>,
    thread: &ThreadId,
    chat: &Chat,
    presets: &[Preset],
    cx: &App,
) -> impl IntoElement + use<> {
    let selected = selected_preset(&chat.options, presets, &chat.models);
    let selected = selected.map(|it| it.name.as_str());
    let buttons = presets.iter().map(|preset| {
        let (state, thread) = (state.clone(), thread.clone());
        let chosen = preset.clone();
        Button::new(SharedString::from(format!("preset-{}", preset.name)))
            .small()
            .ghost()
            .max_w_full()
            .label(preset.name.clone())
            .tooltip(about(preset, chat))
            .selected(selected == Some(preset.name.as_str()))
            .when(mode_of(preset).is_some_and(Mode::is_free), |this| {
                this.icon(
                    Icon::new(assets::IconName::TriangleAlert)
                        .text_color(cx.theme().warning),
                )
                .text_color(cx.theme().warning)
            })
            .on_click(move |_, _, cx| {
                change(&state, cx, |it, cx| {
                    it.apply(thread.clone(), chosen.clone(), cx);
                });
            })
    });
    h_flex()
        .min_w_0()
        .max_w_full()
        .flex_wrap()
        .gap_1()
        .children(buttons)
}

/// The mode, the model and the effort that hold now, whoever has chosen them.
pub(crate) fn now(chat: &Chat, cx: &App) -> impl IntoElement + use<> {
    let options = &chat.options;
    let mode = options.mode;
    let effort = options.effort.as_deref().map(effort_name);
    let words = [
        Some(mode.name().to_string()),
        Some(model_name(chat)),
        effort,
    ];
    let words: Vec<_> = words.into_iter().flatten().collect();
    let text = SharedString::from(words.join(" · "));
    // In a narrow panel the end of the text is only here.
    let about = format!("{text}. {}: {}", mode.name(), mode.description());
    h_flex()
        .id("choices")
        .test_support()
        .aria_label(text.clone())
        .min_w_0()
        .max_w_full()
        .gap_1()
        .px_1()
        .when(mode.is_free(), |this| {
            this.child(
                Icon::new(assets::IconName::TriangleAlert)
                    .xsmall()
                    .text_color(cx.theme().warning),
            )
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text),
        )
        .tooltip(does(about))
}

/// What a click sets, for the user.
fn about(preset: &Preset, chat: &Chat) -> String {
    let choices = choices_of(preset);
    let sets = choices.iter().filter_map(|choice| match choice {
        ChatOption::Model(name) => {
            let name = name.as_deref()?;
            let known = chat.models.iter().find(|it| it.value == name);
            let name = known.map_or(name, |it| it.name.as_str());
            Some(format!("the model {name}"))
        }
        ChatOption::Effort(effort) => {
            Some(format!("the effort {}", effort_name(effort.as_deref()?)))
        }
        ChatOption::Mode(mode) => {
            Some(format!("the mode {} ({})", mode.name(), mode.description()))
        }
    });
    let sets: Vec<_> = sets.collect();
    let sets = if sets.is_empty() {
        "Leaves the model, the effort and the mode as they are".to_string()
    } else {
        format!("Sets {}", sets.join(", "))
    };
    if preset.system.is_some() {
        format!(
            "{sets}. Its text for the system prompt holds only for threads that start with it"
        )
    } else {
        sets
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use thread::{ChatOptions, ClaudeState, Model, Moment, Queue, SystemText};

    use super::*;

    #[test]
    fn a_button_says_what_it_sets() {
        let chat = Chat {
            options: ChatOptions::default(),
            models: Arc::new(vec![Model {
                value: "opus".into(),
                name: "Opus".into(),
                ..Model::default()
            }]),
            context: None,
            requests: Vec::new(),
            queue: Queue::default(),
            moment: Moment::default(),
            claude: ClaudeState::Off,
            note: None,
        };
        let mut preset = Preset {
            name: "Daily".into(),
            model: Some("opus".into()),
            effort: Some("xhigh".into()),
            mode: Some("plan".into()),
            system: None,
        };
        let sets = "Sets the model Opus, the effort Extra high, the mode Plan (Only reads, and \
                    proposes a plan)";
        assert_eq!(about(&preset, &chat), sets);
        preset.system = Some(SystemText::new("Be brief."));
        let told = about(&preset, &chat);
        assert!(told.starts_with(sets) && told.ends_with("that start with it"));
        assert!(!told.contains("brief"));
        (preset.model, preset.effort, preset.mode) = (None, None, None);
        assert!(about(&preset, &chat).starts_with("Leaves the model"));
    }
}
