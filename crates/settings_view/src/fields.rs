//! What a setting is changed by, by its kind. Those of the kit are made anew with each draw. A list, a
//! colour and a font have a field of our own, which keeps what is being written.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::{
    Sizable,
    input::{Input, InputEvent, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectState},
    setting::{NumberFieldOptions, SettingField, SettingItem},
};
use gpui_kit::{
    App, AppContext, Context, Entity, Focusable, ParentElement, SharedString,
    Styled, Window, div, px,
};
use serde_json::{Value, json};
use settings::{Kind, SETTINGS, Setting};
use window::WindowState;

use crate::presets;

/// Gives a setting another value, `None` is its default.
pub(crate) type Set = Rc<dyn Fn(&'static str, Option<Value>, &mut App)>;

type Fonts = SelectState<SearchableVec<SharedString>>;

/// The first of the fonts, it stands for the default one.
const DEFAULT: SharedString = SharedString::new_static("Default");

pub(crate) struct Fields {
    set: Set,
    /// Those of lists and of colours, which are taken once they are whole.
    texts: HashMap<&'static str, Entity<InputState>>,
    fonts: HashMap<&'static str, Entity<Fonts>>,
    /// Those of the system, empty until they are read.
    names: Vec<SharedString>,
}

impl Fields {
    pub fn new<V: 'static>(
        set: Set,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let (mut texts, mut fonts) = (HashMap::new(), HashMap::new());
        for setting in &SETTINGS {
            let key = setting.key;
            match setting.kind {
                Kind::List | Kind::Color | Kind::Colors { .. } => {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    let set = set.clone();
                    cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                        // A space at the end is where the next word begins, so it waits for the end.
                        if let InputEvent::Blur | InputEvent::PressEnter { .. } =
                            event
                        {
                            let text = input.read(cx).value();
                            let value = if setting.kind == Kind::Color {
                                json!(text.trim())
                            } else {
                                json!(text.split_whitespace().collect::<Vec<_>>())
                            };
                            let set = set.clone();
                            cx.defer(move |cx| set(key, Some(value), cx));
                        }
                    })
                    .detach();
                    texts.insert(key, input);
                }
                Kind::Font => {
                    let items = SearchableVec::new(vec![DEFAULT]);
                    let font = cx.new(|cx| {
                        SelectState::new(items, None, window, cx).searchable(true)
                    });
                    let set = set.clone();
                    cx.subscribe(&font, move |_, _, event: &SelectEvent<_>, cx| {
                        let SelectEvent::Confirm(Some(name)) = event else {
                            return;
                        };
                        let value = (*name != DEFAULT).then(|| json!(name.as_ref()));
                        let set = set.clone();
                        cx.defer(move |cx| set(key, value, cx));
                    })
                    .detach();
                    fonts.insert(key, font);
                }
                _ => {}
            }
        }
        Self {
            set,
            texts,
            fonts,
            names: Vec::new(),
        }
    }

    pub(crate) fn set_fonts<V: 'static>(
        &mut self,
        names: Vec<String>,
        state: &Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        // The system has its own ones under names with a dot.
        let names = names.into_iter().filter(|name| !name.starts_with('.'));
        self.names = names.map(SharedString::from).collect();
        for font in self.fonts.values() {
            let items = SearchableVec::new(self.items(None));
            font.update(cx, |font, cx| font.set_items(items, window, cx));
        }
        self.follow(state, window, cx);
    }

    fn items(&self, other: Option<&SharedString>) -> Vec<SharedString> {
        let names = [DEFAULT].into_iter().chain(self.names.iter().cloned());
        names.chain(other.cloned()).collect()
    }

    /// Gives the fields what the settings have now, but for the one that is being written in.
    pub fn follow<V: 'static>(
        &self,
        state: &Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let values = state.read(cx).settings(cx).values();
        for setting in &SETTINGS {
            let Some(value) = setting.value(&values) else {
                continue;
            };
            if let Some(input) = self.texts.get(setting.key) {
                let text = words(value);
                let state = input.read(cx);
                let is_written_in = state.focus_handle(cx).is_focused(window);
                if !is_written_in && state.value() != text {
                    input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
            }
            if let Some(font) = self.fonts.get(setting.key) {
                let name = value.as_str().unwrap_or_default();
                let name = if setting.is_default(value) {
                    DEFAULT
                } else {
                    SharedString::from(name.to_string())
                };
                if font.read(cx).selected_value() == Some(&name) {
                    continue;
                }
                let is_known = name == DEFAULT || self.names.contains(&name);
                font.update(cx, |font, cx| {
                    if !is_known {
                        // One that is not installed, it was written by hand.
                        let items = SearchableVec::new(self.items(Some(&name)));
                        font.set_items(items, window, cx);
                    }
                    font.set_selected_value(&name, window, cx);
                });
            }
        }
    }

    /// The row of a setting that has `value` now.
    pub fn item(
        &self,
        setting: &'static Setting,
        value: &Value,
        state: &Entity<WindowState>,
        cx: &App,
    ) -> SettingItem {
        let key = setting.key;
        let default = setting.default_value();
        let set = self.set.clone();
        let text = |value: &Value| {
            SharedString::from(value.as_str().unwrap_or_default().to_string())
        };
        let choices = |choices: Vec<(SharedString, SharedString)>| {
            let now = text(value);
            let set = self.set.clone();
            let field = SettingField::scrollable_dropdown(
                choices,
                move |_| now.clone(),
                move |chosen, cx| set(key, Some(json!(chosen.as_ref())), cx),
            );
            field.default_value(text(&default))
        };
        let item = match setting.kind {
            Kind::Switch => {
                let now = value.as_bool().unwrap_or_default();
                let field = SettingField::switch(
                    move |_| now,
                    move |is_on, cx| set(key, Some(json!(is_on)), cx),
                );
                let default = default.as_bool().unwrap_or_default();
                SettingItem::new(setting.title, field.default_value(default))
            }
            Kind::Number { min, max, step } | Kind::Whole { min, max, step } => {
                let now = value.as_f64().unwrap_or_default();
                let is_whole = matches!(setting.kind, Kind::Whole { .. });
                let field = SettingField::number_input(
                    NumberFieldOptions { min, max, step },
                    move |_| now,
                    move |number, cx| {
                        let number = if is_whole { number.round() } else { number };
                        set(key, Some(json!(number)), cx);
                    },
                );
                let default = default.as_f64().unwrap_or_default();
                SettingItem::new(setting.title, field.default_value(default))
            }
            Kind::Text => {
                let now = text(value);
                let field = SettingField::input(
                    move |_| now.clone(),
                    move |text, cx| set(key, Some(json!(text.as_ref())), cx),
                );
                SettingItem::new(setting.title, field.default_value(text(&default)))
            }
            Kind::Choice(all) => {
                let all = all.iter().map(|(name, label)| {
                    (SharedString::from(*name), SharedString::from(*label))
                });
                SettingItem::new(setting.title, choices(all.collect()))
            }
            Kind::Preset => {
                let presets = &state.read(cx).settings(cx).claude.presets;
                let names = presets.iter().map(|it| it.name.as_str());
                let names = [("", "None")]
                    .into_iter()
                    .chain(names.map(|name| (name, name)));
                let names = names.map(|(name, label)| {
                    (
                        SharedString::from(name.to_string()),
                        SharedString::from(label.to_string()),
                    )
                });
                SettingItem::new(setting.title, choices(names.collect()))
            }
            Kind::Presets => return presets::item(setting, state, cx),
            Kind::Theme { is_dark } => {
                let names = ui::theme_names(is_dark, cx).into_iter();
                let names = names.map(|name| (name.clone(), name));
                SettingItem::new(setting.title, choices(names.collect()))
            }
            Kind::List | Kind::Color | Kind::Colors { .. } | Kind::Font => {
                let is_default = setting.is_default(value);
                let (list, font) = (self.texts.get(key), self.fonts.get(key));
                let (list, font) = (list.cloned(), font.cloned());
                let title = setting.title;
                let field =
                    SettingField::<SharedString>::render(move |options, _, _| {
                        let list = list.as_ref().map(|input| {
                            Input::new(input)
                                .aria_label(title)
                                .with_size(options.size())
                        });
                        let font = font.as_ref().map(|font| {
                            Select::new(font)
                                .accessibility_label(title)
                                .with_size(options.size())
                        });
                        // Not by the letters: larger ones leave less place for it.
                        div().w(px(224.)).children(list).children(font)
                    });
                let field = field
                    .on_reset(move |_| !is_default, move |_, cx| set(key, None, cx));
                SettingItem::new(title, field)
            }
        };
        item.description(setting.about)
    }
}

fn words(value: &Value) -> SharedString {
    if let Some(text) = value.as_str() {
        return text.to_string().into();
    }
    let items = value.as_array().into_iter().flatten();
    let items: Vec<_> = items.filter_map(Value::as_str).collect();
    items.join(" ").into()
}
