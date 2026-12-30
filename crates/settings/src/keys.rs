//! The keys as they are in a file: `defaults/keymap.toml` and `keymap.toml` of the user have the same
//! shape. Which actions and contexts there are only the window knows, so it checks them.

use toml_edit::{ImDocument, Item, TableLike};

use crate::{Problem, line_of, syntax};

/// One row of a file: the key does the action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    /// In the file, from one.
    pub line: usize,
    /// As GPUI has it, `cmd-shift-p` or `cmd-k cmd-r`.
    pub key: String,
    /// The name of the action, with `-` before it the key does it no more, and `none` leaves the key to
    /// the program in a terminal.
    pub action: String,
    /// Where it holds, `None` is everywhere.
    pub context: Option<String>,
}

/// The rows, and what is wrong with those that are left out. An error is for a text that is no TOML.
pub(crate) fn read(text: &str) -> Result<(Vec<KeyRow>, Vec<Problem>), Problem> {
    let document = ImDocument::parse(text).map_err(|it| syntax(text, &it))?;
    let (mut rows, mut problems) = (Vec::new(), Vec::new());
    for (name, item) in document.iter() {
        let line = |item: &Item| {
            let span = item.span();
            span.map_or(1, |span| line_of(text, span.start))
        };
        let Some(tables) = item.as_array_of_tables().filter(|_| name == "keys")
        else {
            let message = format!("only [[keys]] can be here, not {name}");
            problems.push(Problem::at(line(item), message));
            continue;
        };
        for table in tables {
            let at = table.span().map_or(1, |span| line_of(text, span.start));
            match row(table, at) {
                Ok(row) => rows.push(row),
                Err(message) => problems.push(Problem::at(at, message)),
            }
        }
    }
    Ok((rows, problems))
}

fn row(table: &dyn TableLike, line: usize) -> Result<KeyRow, String> {
    let known = ["key", "action", "context"];
    if let Some((other, _)) = table.iter().find(|(name, _)| !known.contains(name)) {
        return Err(format!("there is no {other}, only key, action and context"));
    }
    let text = |name: &str| match table.get(name) {
        None => Ok(None),
        Some(item) => match item.as_str().map(str::trim) {
            Some(text) if !text.is_empty() => Ok(Some(text.to_string())),
            _ => Err(format!("{name} has to be a text in quotes")),
        },
    };
    let needed =
        |name: &str| text(name)?.ok_or_else(|| format!("{name} is missing"));
    Ok(KeyRow {
        line,
        key: needed("key")?,
        action: needed("action")?,
        context: text("context")?,
    })
}

/// The default keys, the only place where they are.
///
/// # Panics
///
/// Never, a test reads the same file.
#[must_use]
pub fn default_keys() -> Vec<KeyRow> {
    let read = read(include_str!("../../../defaults/keymap.toml"));
    let (rows, _) = read.expect("the default keys are TOML");
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_has_a_key_an_action_and_a_context() {
        let text = "# mine\n[[keys]]\nkey = \"cmd-b\"\naction = \"aigent::Save\"\n\n\
                    [[keys]]\nkey = \"cmd-k cmd-b\"\naction = \"-aigent::Save\"\n\
                    context = \"Terminal\"\n";
        let (rows, problems) = read(text).unwrap();
        assert_eq!(problems, []);
        let row = |line, key: &str, action: &str, context: Option<&str>| KeyRow {
            line,
            key: key.into(),
            action: action.into(),
            context: context.map(Into::into),
        };
        assert_eq!(
            rows,
            [
                row(2, "cmd-b", "aigent::Save", None),
                row(6, "cmd-k cmd-b", "-aigent::Save", Some("Terminal")),
            ]
        );
    }

    #[test]
    fn a_wrong_row_is_told_and_the_others_hold() {
        let text = "[[keys]]\nkey = \"a\"\n[[keys]]\nkey = 1\naction = \"b\"\n\
                    [[keys]]\nkey = \"a\"\naction = \"b\"\nwhen = \"c\"\n\
                    [[keys]]\nkey = \"a\"\naction = \"b\"\n[[other]]\n";
        let (rows, problems) = read(text).unwrap();
        assert_eq!(rows.len(), 1);
        let problems: Vec<_> = problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            problems[..3],
            [
                "line 1: action is missing",
                "line 3: key has to be a text in quotes",
                "line 6: there is no when, only key, action and context",
            ]
        );
        assert_eq!(problems.len(), 4);
    }

    #[test]
    fn the_default_keys_are_without_a_mistake() {
        let (rows, problems) =
            read(include_str!("../../../defaults/keymap.toml")).unwrap();
        assert_eq!(problems, []);
        assert!(rows.len() > 50);
    }
}
