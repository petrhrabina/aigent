//! A change of one setting in the text of `settings.toml`. The comments, the order and what Aigent
//! does not know stay as they are.

use serde_json::Value;
use toml_edit::{Array, DocumentMut, ImDocument, Item, Table};

use crate::table::whole;
use crate::{Kind, Problem, Setting, syntax};

/// The text with the setting changed. `None` and the default value take it out, so that only what is
/// different is written. A text that is not TOML is refused: writing it anew would lose what is in it.
///
/// # Errors
///
/// [`Problem`] when there is no such setting, it cannot have the value, or the text is not TOML.
pub fn changed(
    text: &str,
    key: &str,
    value: Option<&Value>,
) -> Result<String, Problem> {
    let setting = Setting::find(key)
        .ok_or_else(|| Problem::whole(format!("there is no setting {key}")))?;
    if matches!(setting.kind, Kind::Presets | Kind::Profiles) {
        let message = format!("{key} is changed only by hand");
        return Err(Problem::whole(message));
    }
    if let Some(value) = value {
        setting.check(value).map_err(Problem::whole)?;
    }
    let (section, name) = setting.path();
    let text = &renamed(text, section, name)?;
    let mut document: DocumentMut =
        text.parse().map_err(|error| syntax(text, &error))?;
    match value.filter(|value| !setting.is_default(value)) {
        Some(value) => {
            put(&mut document, section, name, &setting.plain(value.clone()))?;
        }
        None => take_out(&mut document, section, name),
    }
    Ok(document.to_string())
}

/// The text in which the setting has its new name in place of the older one with `-`. When it has both, only the
/// new one stays. It is done in the text itself, so that nothing else changes whatever form the section has.
fn renamed(text: &str, section: &str, name: &str) -> Result<String, Problem> {
    let old = name.replace('_', "-");
    let document = ImDocument::parse(text).map_err(|error| syntax(text, &error))?;
    let table = document.get(section).and_then(Item::as_table_like);
    let Some(table) = table.filter(|it| old != name && it.contains_key(&old)) else {
        return Ok(text.to_string());
    };
    if table.contains_key(name) {
        let mut document = document.into_mut();
        take_out(&mut document, section, &old);
        return Ok(document.to_string());
    }
    let mut text = text.to_string();
    // A key has its place in each text that was read.
    if let Some(span) = table.key(&old).and_then(toml_edit::Key::span) {
        text.replace_range(span, name);
    }
    Ok(text)
}

fn put(
    document: &mut DocumentMut,
    section: &str,
    name: &str,
    value: &Value,
) -> Result<(), Problem> {
    if !document.contains_key(section) {
        let mut table = Table::new();
        // The comments of a file without any setting belong to its end, and stay at its beginning.
        if document.is_empty() {
            let comments = document.trailing().as_str().unwrap_or_default();
            let comments = comments.to_string();
            table.decor_mut().set_prefix(comments);
            document.set_trailing("");
        } else {
            table.decor_mut().set_prefix("\n");
        }
        document.insert(section, Item::Table(table));
    }
    let item = document.get_mut(section);
    let Some(table) = item.and_then(Item::as_table_like_mut) else {
        let message = format!("{section} is not a section, so nothing can be in it");
        return Err(Problem::whole(message));
    };
    let mut new = toml(value);
    match table.get_mut(name).and_then(Item::as_value_mut) {
        Some(old) => {
            // With the comment that is after it.
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        None => {
            table.insert(name, Item::Value(new));
        }
    }
    Ok(())
}

fn take_out(document: &mut DocumentMut, section: &str, name: &str) {
    let item = document.get_mut(section);
    let Some(table) = item.and_then(Item::as_table_like_mut) else {
        return;
    };
    let Some(key) = table.key(name) else {
        return;
    };
    let above = key.leaf_decor().prefix().and_then(|it| it.as_str());
    let above = above.unwrap_or_default().to_string();
    let next = table.iter().map(|(key, _)| key.to_string());
    let next = next.skip_while(|key| key != name).nth(1);
    table.remove(name);
    // The comments above it can be about the ones below too.
    let mut is_done = !above.contains('#');
    if !is_done
        && let Some(next) = next
        && let Some(mut key) = table.key_mut(&next)
    {
        let own = key.leaf_decor().prefix().and_then(|it| it.as_str());
        let both = format!("{above}{}", own.unwrap_or_default());
        key.leaf_decor_mut().set_prefix(both);
        is_done = true;
    }
    let is_empty = table.is_empty();
    if !is_done {
        put_after(document, section, &above);
    }
    if is_empty {
        let table = document.get(section).and_then(Item::as_table);
        let comments = table.and_then(|it| it.decor().prefix()?.as_str());
        if comments.is_none_or(|it| !it.contains('#')) {
            document.remove(section);
        }
    }
}

/// Puts comments after the last setting of a section: above the next one, or to the end of the file.
fn put_after(document: &mut DocumentMut, section: &str, comments: &str) {
    let place = |item: &Item| item.as_table().and_then(Table::position);
    let own = document.get(section).and_then(place);
    let mut later: Vec<_> = document
        .iter()
        .filter_map(|(name, item)| Some((place(item)?, name.to_string())))
        .filter(|(at, _)| own.is_some_and(|own| *at > own))
        .collect();
    later.sort();
    let next = later.first().map(|(_, name)| name.as_str());
    if let Some(table) = next.and_then(|name| document.get_mut(name)?.as_table_mut())
    {
        let own = table.decor().prefix().and_then(|it| it.as_str());
        let both = format!("{comments}{}", own.unwrap_or_default());
        table.decor_mut().set_prefix(both);
    } else {
        let own = document.trailing().as_str().unwrap_or_default();
        let both = format!("{comments}{own}");
        document.set_trailing(both);
    }
}

fn toml(value: &Value) -> toml_edit::Value {
    match value {
        Value::Bool(is_so) => (*is_so).into(),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(whole), _) => whole.into(),
            // The window has all numbers with a fraction.
            (_, Some(number)) => {
                whole(number).map_or_else(|| number.into(), Into::into)
            }
            (_, None) => 0.0.into(),
        },
        Value::String(text) => text.as_str().into(),
        Value::Array(items) => {
            let items = items.iter().map(toml);
            toml_edit::Value::Array(items.collect::<Array>())
        }
        // No setting is so, `Setting::check` has refused it.
        Value::Null | Value::Object(_) => "".into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FILE: &str = "# mine\n\n[editor] # code\n# large, for my eyes\nfont_size = 18 # px\n\
                        wrap = true\nof-a-later-version = [1, 2]\n\n[other]\nx = 1\n# the end\n";

    #[test]
    fn a_change_keeps_the_comments_and_what_is_not_known() {
        let text = changed(FILE, "editor.font_size", Some(&json!(20.0))).unwrap();
        assert_eq!(text, FILE.replace("18", "20"));
        let text = changed(&text, "window.zoom", Some(&json!(1.2))).unwrap();
        assert!(text.contains("[window]\nzoom = 1.2\n"), "{text}");
        for kept in [
            "# mine",
            "# code",
            "# large",
            "# px",
            "[1, 2]",
            "x = 1",
            "# the end",
        ] {
            assert!(text.contains(kept), "{kept} in {text}");
        }
        let list = json!(["-l", "-i"]);
        let text = changed("", "terminal.shell_arguments", Some(&list)).unwrap();
        assert_eq!(text, "[terminal]\nshell_arguments = [\"-l\", \"-i\"]\n");
    }

    #[test]
    fn the_new_name_comes_in_the_place_of_the_old_one() {
        let changed =
            |text: &str| changed(text, "editor.tab_width", Some(&json!(2))).unwrap();
        for (old, new) in [
            (
                "# mine\n[editor] # code\n# why\ntab-width = 8 # wide\nfont-size = 9\n",
                "# mine\n[editor] # code\n# why\ntab_width = 2 # wide\nfont-size = 9\n",
            ),
            (
                "editor = { wrap = true, tab-width = 8 } # one line\n",
                "editor = { wrap = true, tab_width = 2 } # one line\n",
            ),
            (
                "editor.wrap = true\neditor.tab-width = 8 # dots\n\n[window]\nzoom = 2\n",
                "editor.wrap = true\neditor.tab_width = 2 # dots\n\n[window]\nzoom = 2\n",
            ),
            (
                "[editor]\n\"tab-width\"  = 8\n",
                "[editor]\ntab_width  = 2\n",
            ),
            (
                "[editor]\ntab-width = 8 # old\ntab_width = 4 # new\n",
                "[editor]\ntab_width = 2 # new\n",
            ),
        ] {
            assert_eq!(changed(old), new);
        }
        let back =
            super::changed("[editor]\ntab-width = 8\n", "editor.tab_width", None);
        assert_eq!(back.unwrap(), "");
    }

    #[test]
    fn only_what_is_different_is_written() {
        let text = changed(FILE, "editor.font_size", Some(&json!(13.0))).unwrap();
        assert!(!text.contains("font_size"), "{text}");
        // The comment above it stays, now above the next one.
        assert!(text.contains("# large, for my eyes\nwrap = true"), "{text}");
        assert_eq!(changed("", "editor.wrap", Some(&json!(false))).unwrap(), "");
        assert_eq!(
            changed("[editor]\nwrap = true\n", "editor.wrap", None).unwrap(),
            ""
        );

        let last = "[editor]\n# why\nwrap = true\n";
        let text = changed(last, "editor.wrap", None).unwrap();
        assert!(text.contains("# why") && !text.contains("wrap"), "{text}");
        let last = "[editor]\n# why\nwrap = true\n[window]\nzoom = 2.0\n";
        let text = changed(last, "editor.wrap", None).unwrap();
        assert!(
            text.contains("# why") && text.contains("zoom = 2.0"),
            "{text}"
        );
        assert!(text.parse::<DocumentMut>().is_ok(), "{text}");
    }

    #[test]
    fn the_comments_of_an_empty_file_stay_above() {
        let text = changed("# mine\n", "editor.wrap", Some(&json!(true))).unwrap();
        assert_eq!(text, "# mine\n[editor]\nwrap = true\n");
    }

    #[test]
    fn the_presets_stay_as_they_are_written() {
        let presets = "# mine\n[[claude.presets]]\nname = \"A\" # the first\n\n\
                       [[claude.presets]]\nname = \"B\"\n";
        let name = Some(json!("B"));
        let text = changed(presets, "claude.default_preset", name.as_ref()).unwrap();
        assert!(
            text.contains(presets.trim_start_matches("# mine\n")),
            "{text}"
        );
        let (settings, problems) = crate::Settings::default().read(&text);
        assert_eq!(problems, []);
        assert_eq!(settings.claude.default_preset, "B");
        assert_eq!(settings.claude.presets.len(), 2);
        let text = changed(&text, "claude.default_preset", None).unwrap();
        assert_eq!(crate::Settings::default().read(&text).1, []);
        assert!(text.contains("name = \"A\" # the first"), "{text}");
        assert!(changed(&text, "claude.presets", Some(&json!([]))).is_err());
    }

    #[test]
    fn a_broken_file_and_a_wrong_value_are_refused() {
        let error = changed("[editor\n", "editor.wrap", None).unwrap_err();
        assert_eq!(error.line, Some(1));
        let wrong = changed("", "editor.wrap", Some(&json!(3)));
        assert!(wrong.is_err());
        let error = changed("editor = 3\n", "editor.wrap", Some(&json!(true)));
        assert!(error.is_err());
        // A section on one line is one too.
        let text = changed(
            "editor = { wrap = true }\n",
            "editor.tab_width",
            Some(&json!(2)),
        );
        let text = text.unwrap();
        assert!(
            text.starts_with("editor = {") && text.contains("tab_width = 2"),
            "{text}"
        );
    }
}
