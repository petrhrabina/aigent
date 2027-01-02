//! The keys: those of the kit, over them `defaults/keymap.toml`, and over both `keymap.toml` of the user.
//! All are bound again when the file of the user changes. What the window shows as a key of a command is
//! looked up in what is bound, so it is always the one that holds.

use std::rc::Rc;

use gpui_kit::component::kbd::Kbd;
use gpui_kit::{
    Action, App, FocusHandle, Global, KeyBinding, KeyBindingContextPredicate,
    KeyContext, NoAction, Result, Unbind, Window,
};
use settings::{KeyRow, Problem};

use crate::menu;

/// Where a command may have its key when it has none in the whole window.
const PLACES: [&str; 4] = [
    "Input mode=editor",
    "Terminal",
    "ThreadRequest",
    "ThreadMessage",
];

/// The names of keys that are not one letter.
const NAMED: [&str; 15] = [
    "backspace",
    "delete",
    "down",
    "end",
    "enter",
    "escape",
    "home",
    "insert",
    "left",
    "pagedown",
    "pageup",
    "right",
    "space",
    "tab",
    "up",
];

/// The keys that the kit has bound for its components.
struct OfKit(Vec<KeyBinding>);

impl Global for OfKit {}

/// Binds the default keys. Is called once at the start, after the kit has bound its own.
pub(crate) fn init(cx: &mut App) {
    let of_kit = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(OfKit(of_kit));
    load(&[], cx);
}

/// Binds all keys anew. The answer is what is wrong with the rows of the user, the others hold.
pub(crate) fn load(of_user: &[KeyRow], cx: &mut App) -> Vec<Problem> {
    let mut keys = cx.global::<OfKit>().0.clone();
    for row in settings::default_keys() {
        match binding(&row, cx) {
            Ok(binding) => keys.push(binding),
            Err(error) => {
                tracing::error!(line = row.line, error, "a wrong default key");
            }
        }
    }
    let mut problems = Vec::new();
    let mut bound: Vec<&KeyRow> = Vec::new();
    for row in of_user {
        match binding(row, cx) {
            Ok(binding) => keys.push(binding),
            Err(error) => {
                problems.push(Problem::at(row.line, error));
                continue;
            }
        }
        if row.action.starts_with('-') {
            continue;
        }
        let mut same = bound.iter();
        let same = same.find(|it| it.key == row.key && it.context == row.context);
        if let Some(before) = same {
            let (key, other) = (&row.key, before.line);
            let message = format!("{key} is on line {other} too, this one holds");
            problems.push(Problem::at(row.line, message));
        }
        bound.push(row);
    }
    cx.clear_key_bindings();
    cx.bind_keys(keys);
    // The menu has read its keys when it was made.
    menu::set(cx);
    problems
}

fn binding(row: &KeyRow, cx: &App) -> Result<KeyBinding, String> {
    let known = |name: &str| {
        let action = cx.build_action(name, None);
        action.map_err(|_| format!("there is no action {name}"))
    };
    let action: Box<dyn Action> = match row.action.as_str() {
        "none" => Box::new(NoAction),
        name => match name.strip_prefix('-') {
            Some(name) => {
                known(name)?;
                Box::new(Unbind(name.to_string().into()))
            }
            None => known(name)?,
        },
    };
    let context = match &row.context {
        None => None,
        Some(context) => {
            let parsed = KeyBindingContextPredicate::parse(context);
            let parsed =
                parsed.map_err(|_| format!("the context {context} is not valid"))?;
            Some(Rc::new(parsed))
        }
    };
    let wrong = || format!("there is no key {}", row.key);
    let binding = KeyBinding::load(&row.key, action, context, false, None, cx);
    let binding = binding.map_err(|_| wrong())?;
    let mut strokes = binding.keystrokes().iter();
    if strokes.all(|it| is_key(it.key())) {
        Ok(binding)
    } else {
        Err(wrong())
    }
}

/// GPUI takes any word for a key, one that is not on a keyboard would never come.
fn is_key(name: &str) -> bool {
    let is_function = || {
        let number = name.strip_prefix('f').map(str::parse);
        matches!(number, Some(Ok(1..=35_u8)))
    };
    name.chars().count() == 1 || NAMED.contains(&name) || is_function()
}

/// The key that runs the action from `focus`. A command that has none there shows the one from the editor,
/// a terminal or a request, where it does the same.
pub(crate) fn key_of(
    action: &dyn Action,
    focus: Option<&FocusHandle>,
    window: &Window,
) -> Option<Kbd> {
    let here = match focus {
        Some(focus) => Kbd::binding_for_action_in(action, focus, window),
        None => Kbd::global_binding_for_action(action, window),
    };
    here.or_else(|| {
        PLACES.iter().find_map(|place| {
            let context = KeyContext::parse(place).ok()?;
            let binding = window
                .highest_precedence_binding_for_action_in_context(action, context)?;
            // One of the whole window does something else where the user is.
            binding.predicate()?;
            Kbd::binding_for_action(action, Some(place), window)
        })
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::ThemeRegistry;
    use settings::{Configuration, KeyRow};

    use super::{binding, init, load};
    use crate::actions;

    #[gpui_kit::test]
    fn every_default_key_and_every_command_is_known(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for row in settings::default_keys() {
                let bound = binding(&row, cx).map(|_| ());
                assert_eq!(bound, Ok(()), "line {}", row.line);
            }
            let mut labels = Vec::new();
            for (label, _, action) in actions::commands() {
                assert_ne!(label, "");
                assert!(!labels.contains(&label), "{label} is there twice");
                labels.push(label);
                let row = KeyRow {
                    line: 1,
                    key: "ctrl-alt-cmd-x".into(),
                    action: action.name().into(),
                    context: None,
                };
                let bound = binding(&row, cx).map(|_| ());
                assert_eq!(bound, Ok(()), "{label} cannot have a key");
            }
        });
    }

    /// What the user copies from `docs/products/settings.md` has to work.
    #[gpui_kit::test]
    fn the_examples_in_the_docs_are_right(cx: &mut TestAppContext) {
        let docs = include_str!("../../../docs/products/settings.md");
        let examples = |language: &str| -> Vec<_> {
            let start = format!("```{language}\n");
            let parts = docs.split(start.as_str()).skip(1);
            parts.map(|it| it.split("```").next().unwrap()).collect()
        };
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let [settings, profiles, presets, keys] = examples("toml")[..] else {
                panic!(
                    "examples of the settings, of profiles, of presets and of the keys"
                );
            };
            let read = Configuration::default().next(Ok(settings), Ok(keys));
            assert_eq!(read.settings_problems, []);
            assert_eq!(read.keys_problems, []);
            assert!(read.settings.editor.format_on_save);
            assert_eq!(read.keys.len(), 4);
            assert_eq!(load(&read.keys, cx), []);
            let read = Configuration::default().next(Ok(profiles), Ok(""));
            assert_eq!(read.settings_problems, []);
            assert_eq!(read.settings.claude.profiles.len(), 2);
            let read = Configuration::default().next(Ok(presets), Ok(""));
            assert_eq!(read.settings_problems, []);
            assert_eq!(read.settings.claude.presets.len(), 2);
            assert!(read.settings.claude.preset_of_new().is_some());
            let [theme] = examples("json")[..] else {
                panic!("one example of a theme");
            };
            let themes = ThemeRegistry::global_mut(cx);
            themes.load_themes_from_str(theme).unwrap();
            assert!(themes.themes().contains_key("Noc"));
        });
    }

    #[gpui_kit::test]
    fn wrong_rows_are_told_and_the_others_hold(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let row =
                |line, key: &str, action: &str, context: Option<&str>| KeyRow {
                    line,
                    key: key.into(),
                    action: action.into(),
                    context: context.map(Into::into),
                };
            let rows = [
                row(1, "cmd-e", "aigent::Fly", None),
                row(2, "cmd-foo", "aigent::Save", None),
                row(3, "cmd-e", "aigent::Save", Some("&&")),
                row(4, "cmd-e", "aigent::Save", None),
                row(5, "cmd-e", "aigent::SaveAll", None),
                row(6, "cmd-b", "-aigent::ToggleSidebar", None),
                row(7, "cmd-b", "aigent::GoBack", None),
            ];
            let problems = load(&rows, cx);
            let problems: Vec<_> =
                problems.iter().map(ToString::to_string).collect();
            assert_eq!(
                problems,
                [
                    "line 1: there is no action aigent::Fly",
                    "line 2: there is no key cmd-foo",
                    "line 3: the context && is not valid",
                    "line 5: cmd-e is on line 4 too, this one holds",
                ]
            );
        });
    }
}
