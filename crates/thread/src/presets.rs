//! What a preset of the settings chooses for a thread, and which one a thread works by.

use settings::Preset;

use crate::choices::{mode_named, model_named};
use crate::{ChatOption, ChatOptions, Mode, Model};

/// When Claude asks with the preset, `None` leaves it as it is.
#[must_use]
pub fn mode_of(preset: &Preset) -> Option<Mode> {
    preset.mode.as_deref().and_then(mode_named)
}

/// What the preset names, in the order in which it has to be chosen: which efforts and modes there are is up
/// to the model.
#[must_use]
pub fn choices_of(preset: &Preset) -> Vec<ChatOption> {
    let model = preset.model.clone();
    let effort = preset.effort.clone();
    let choices = [
        model.map(|it| ChatOption::Model(Some(it))),
        effort.map(|it| ChatOption::Effort(Some(it))),
        mode_of(preset).map(ChatOption::Mode),
    ];
    choices.into_iter().flatten().collect()
}

/// The preset whose choices the thread has now, whoever has made them. Of more such presets it is the one
/// that names the most, and then the first. One that chooses nothing is never selected.
#[must_use]
pub fn selected_preset<'a>(
    options: &ChatOptions,
    presets: &'a [Preset],
    models: &[Model],
) -> Option<&'a Preset> {
    let model = options.model.as_deref();
    let named = |preset: &Preset| -> Option<usize> {
        let choices = choices_of(preset);
        let is_so = choices.iter().all(|choice| match choice {
            ChatOption::Model(wanted) => {
                is_same_model(model, wanted.as_deref(), models)
            }
            ChatOption::Effort(wanted) => options.effort == *wanted,
            ChatOption::Mode(wanted) => options.mode == *wanted,
        });
        // The text of a thread stays, so another one is no reason against.
        let has_text = preset.system.is_some() && preset.system == options.system;
        let count = choices.len() + usize::from(has_text);
        (is_so && count > 0).then_some(count)
    };
    let mut best: Option<(usize, &Preset)> = None;
    for preset in presets {
        if let Some(count) = named(preset)
            && best.is_none_or(|(most, _)| count > most)
        {
            best = Some((count, preset));
        }
    }
    best.map(|(_, preset)| preset)
}

/// The same model has a short name and a whole one.
fn is_same_model(one: Option<&str>, other: Option<&str>, models: &[Model]) -> bool {
    let value = |name: Option<&str>| {
        let name = name.unwrap_or(Model::DEFAULT);
        let known = model_named(models, name);
        known.map_or_else(|| name.to_string(), |it| it.value.clone())
    };
    value(one) == value(other)
}

#[cfg(test)]
mod tests {
    use settings::{PRESET_MODES, SystemText};

    use super::*;

    fn preset(
        name: &str,
        model: &str,
        effort: &str,
        mode: &str,
        system: &str,
    ) -> Preset {
        let given = |text: &str| Some(text.to_string()).filter(|it| !it.is_empty());
        Preset {
            name: name.into(),
            model: given(model),
            effort: given(effort),
            mode: given(mode),
            system: given(system).map(SystemText::new),
        }
    }

    fn options(model: &str, effort: &str, mode: Mode) -> ChatOptions {
        let given = |text: &str| Some(text.to_string()).filter(|it| !it.is_empty());
        ChatOptions {
            mode,
            model: given(model),
            effort: given(effort),
            system: None,
        }
    }

    #[test]
    fn a_preset_can_have_each_mode_that_the_menu_offers() {
        let modes: Vec<_> = PRESET_MODES
            .iter()
            .filter_map(|it| mode_named(it))
            .collect();
        assert_eq!(modes, Mode::OFFERED);
    }

    #[test]
    fn the_model_is_chosen_first_and_the_mode_last() {
        let all = preset("All", "opus", "high", "plan", "Be brief.");
        assert_eq!(
            choices_of(&all),
            [
                ChatOption::Model(Some("opus".into())),
                ChatOption::Effort(Some("high".into())),
                ChatOption::Mode(Mode::Plan),
            ]
        );
        assert_eq!(choices_of(&preset("None", "", "", "", "")), []);
    }

    #[test]
    fn selected_is_the_one_that_names_the_most_of_what_holds() {
        let presets = [
            preset("Nothing", "", "", "", ""),
            preset("Plan", "", "", "plan", ""),
            preset("Daily", "opus", "medium", "plan", ""),
            preset("The same", "opus", "medium", "plan", ""),
            preset("Brief", "opus", "medium", "plan", "Be brief."),
        ];
        let selected = |options: &ChatOptions| {
            let selected = selected_preset(options, &presets, &[]);
            selected.map(|it| it.name.as_str())
        };
        assert_eq!(selected(&options("opus", "high", Mode::Ask)), None);
        assert_eq!(selected(&options("haiku", "", Mode::Plan)), Some("Plan"));
        assert_eq!(
            selected(&options("opus", "medium", Mode::Plan)),
            Some("Daily")
        );
        // Only the thread that has started with the text has it.
        let brief = ChatOptions {
            system: Some(SystemText::new("Be brief.")),
            ..options("opus", "medium", Mode::Plan)
        };
        assert_eq!(selected(&brief), Some("Brief"));
        let moved = ChatOptions {
            model: Some("haiku".into()),
            ..brief
        };
        assert_eq!(selected(&moved), Some("Plan"));
    }

    #[test]
    fn a_model_has_a_short_name_and_a_whole_one() {
        let model = |value: &str, resolved: &str| Model {
            value: value.into(),
            resolved: Some(resolved.into()),
            ..Model::default()
        };
        let models = [
            model("default", "claude-sonnet-new"),
            model("sonnet", "claude-sonnet-new"),
            model("claude-opus-new", "claude-opus-new"),
        ];
        let is_selected = |chosen: &str, wanted: &str| {
            let preset = [preset("A", wanted, "", "", "")];
            let options = options(chosen, "", Mode::Ask);
            selected_preset(&options, &preset, &models).is_some()
        };
        for (chosen, wanted) in [
            ("sonnet", "sonnet"),
            ("sonnet", "claude-sonnet-new"),
            ("claude-sonnet-new", "sonnet"),
            ("claude-opus-new", "opus"),
            ("", "default"),
        ] {
            assert!(is_selected(chosen, wanted), "{chosen} {wanted}");
        }
        // The default one can be another model tomorrow.
        assert!(!is_selected("", "sonnet"));
        assert!(!is_selected("sonnet", "opus"));
    }
}
