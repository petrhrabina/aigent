//! The entries of a front-matter block.
//!
//! Front matter is a list of keys with plain values nearly always, and that is what is read here,
//! line by line. A value with a structure of its own is kept as it is written, and a block with
//! anything unexpected has no entries: it is then shown as its source.

use crate::model::{MetadataEntry, MetadataKind, MetadataValue};

/// The top-level entries of the front matter `text`, or none when it cannot be read.
pub(crate) fn entries(kind: MetadataKind, text: &str) -> Vec<MetadataEntry> {
    let mut entries = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, first)) = entry_start(kind, line) else {
            return Vec::new();
        };
        let is_toml = kind == MetadataKind::Toml;
        // The keys after the name of a section are in it.
        let is_section = is_toml && line.starts_with('[');
        let mut quoted = is_toml && is_in_multiline_string(first, false);
        let mut rest = Vec::new();
        while let Some(line) = lines.next_if(|line| {
            quoted
                || line.trim().is_empty()
                || line.starts_with('#')
                || (is_section && !line.starts_with('['))
                || entry_start(kind, line).is_none()
        }) {
            quoted = is_toml && is_in_multiline_string(line, quoted);
            rest.push(line);
        }
        while rest.last().is_some_and(|line| line.trim().is_empty()) {
            rest.pop();
        }
        // In YAML what belongs to a key is indented, or an item of a list.
        let is_foreign = |line: &&str| {
            !(line.trim().is_empty() || line.starts_with([' ', '\t', '-', '#']))
        };
        if !is_toml && rest.iter().any(is_foreign) {
            return Vec::new();
        }
        let value = match kind {
            MetadataKind::Yaml => yaml_value(first, &rest),
            MetadataKind::Toml => toml_value(first, &rest),
        };
        entries.push(MetadataEntry { key, value });
    }
    entries
}

/// The key a line starts with and what follows on the line.
fn entry_start(kind: MetadataKind, line: &str) -> Option<(String, &str)> {
    if line.starts_with([' ', '\t']) {
        return None;
    }
    if kind == MetadataKind::Toml
        && let Some(section) = line.strip_prefix('[')
    {
        let name = section.trim_start_matches('[');
        let name = &name[..name.find(']')?];
        return (!name.trim().is_empty()).then(|| (name.trim().to_string(), ""));
    }
    let separator = match kind {
        MetadataKind::Yaml => ':',
        MetadataKind::Toml => '=',
    };
    let (key, rest) = match line.chars().next()? {
        quote @ ('"' | '\'') => {
            let length = line[1..].find(quote)?;
            let rest = line[1 + length + 1..].trim_start();
            (&line[1..1 + length], rest.strip_prefix(separator)?)
        }
        _ => line.split_once(separator)?,
    };
    // `a:b` is a word in YAML, and a line of text can have a colon in it too, but a key with
    // these signs is no plain one.
    let is_key = !key.trim().is_empty()
        && !key.starts_with(['-', '#', '[', '{', '&', '*', '!', '|', '>', '?', '%']);
    let is_separated = kind == MetadataKind::Toml
        || rest.is_empty()
        || rest.starts_with([' ', '\t']);
    (is_key && is_separated).then(|| (key.trim().to_string(), rest.trim()))
}

/// Whether the text after `line` is inside a TOML string over several lines.
fn is_in_multiline_string(line: &str, before: bool) -> bool {
    let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
    before != (marks % 2 == 1)
}

fn yaml_value(first: &str, rest: &[&str]) -> MetadataValue {
    let is_block = |sign: char| {
        let options = first.strip_prefix(sign)?;
        let known = |c: char| c.is_ascii_digit() || matches!(c, '+' | '-');
        options.chars().all(known).then_some(())
    };
    if is_block('|').is_some() {
        return MetadataValue::Text(dedented(rest));
    }
    if is_block('>').is_some() {
        return MetadataValue::Text(folded(&dedented(rest)));
    }
    let first = without_comment(first);
    let is_blank = |line: &&str| {
        let line = line.trim();
        line.is_empty() || line.starts_with('#')
    };
    let has_more = !rest.iter().all(is_blank);
    // Tags, anchors, and collections in the notation of JSON.
    if first.starts_with(['[', '{', '&', '*', '!']) {
        return if has_more {
            MetadataValue::Nested(format!("{first}\n{}", rest.join("\n")))
        } else {
            MetadataValue::Code(first.to_string())
        };
    }
    if !has_more {
        return MetadataValue::Text(yaml_scalar(first));
    }
    if first.is_empty() {
        return MetadataValue::Nested(dedented(rest));
    }
    // A plain or quoted value that goes on: its lines are joined.
    let joined = format!("{first}\n{}", dedented(rest));
    MetadataValue::Text(yaml_scalar(&folded(&joined)))
}

/// A value on one line without its quotes.
fn yaml_scalar(value: &str) -> String {
    let inside = |quote: char| value.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(value) = inside('\'') {
        return value.replace("''", "'");
    }
    match inside('"') {
        Some(value) => unescaped(value),
        None => value.to_string(),
    }
}

/// The value without the comment after it. A `#` in quotes or in a word is none.
fn without_comment(value: &str) -> &str {
    let mut quote = None;
    let mut before = ' ';
    for (at, c) in value.char_indices() {
        match quote {
            Some(open) if c == open && before != '\\' => quote = None,
            Some(_) => {}
            None if c == '#' && before.is_whitespace() => {
                return value[..at].trim_end();
            }
            // An apostrophe in a word quotes nothing.
            None if matches!(c, '"' | '\'') && !before.is_alphanumeric() => {
                quote = Some(c);
            }
            None => {}
        }
        before = c;
    }
    value
}

fn toml_value(first: &str, rest: &[&str]) -> MetadataValue {
    let all = if rest.is_empty() {
        first.to_string()
    } else {
        format!("{first}\n{}", rest.join("\n"))
    };
    for quote in ["\"\"\"", "'''"] {
        let inside = |text: &str| {
            let inside = text.strip_prefix(quote)?.strip_suffix(quote)?;
            Some(inside.strip_prefix('\n').unwrap_or(inside).to_string())
        };
        if let Some(text) = inside(&all) {
            return MetadataValue::Text(if quote == "'''" {
                text
            } else {
                unescaped(&text)
            });
        }
    }
    if first.is_empty() {
        // The keys of a section.
        return MetadataValue::Nested(rest.join("\n"));
    }
    let is_blank = |line: &&str| {
        let line = line.trim();
        line.is_empty() || line.starts_with('#')
    };
    if !rest.iter().all(is_blank) {
        return MetadataValue::Nested(all);
    }
    let first = without_comment(first);
    let inside = |quote: char| first.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(text) = inside('\'') {
        MetadataValue::Text(text.to_string())
    } else if let Some(text) = inside('"') {
        MetadataValue::Text(unescaped(text))
    } else if first.starts_with(['[', '{']) {
        MetadataValue::Code(first.to_string())
    } else {
        MetadataValue::Text(first.to_string())
    }
}

/// Replaces the escapes of a string in double quotes that both languages have.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(quoted @ ('"' | '\\' | '/')) => out.push(quoted),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

/// The lines without the indentation they share.
fn dedented(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or_default();
    let lines: Vec<&str> = lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or_default().trim_end())
        .collect();
    lines.join("\n")
}

/// Joins the lines of a paragraph with spaces; an empty line ends one.
fn folded(text: &str) -> String {
    let paragraphs: Vec<String> = text
        .split("\n\n")
        .map(|paragraph| {
            let lines: Vec<&str> = paragraph.lines().map(str::trim).collect();
            lines.join(" ").trim().to_string()
        })
        .collect();
    paragraphs.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(kind: MetadataKind, text: &str) -> Vec<(String, MetadataValue)> {
        entries(kind, text)
            .into_iter()
            .map(|entry| (entry.key, entry.value))
            .collect()
    }

    fn text(key: &str, value: &str) -> (String, MetadataValue) {
        (key.into(), MetadataValue::Text(value.into()))
    }

    fn code(key: &str, value: &str) -> (String, MetadataValue) {
        (key.into(), MetadataValue::Code(value.into()))
    }

    fn nested(key: &str, value: &str) -> (String, MetadataValue) {
        (key.into(), MetadataValue::Nested(value.into()))
    }

    #[test]
    fn yaml_scalars() {
        assert_eq!(
            read(
                MetadataKind::Yaml,
                "# comment\ntitle: Main: it's a page # really\nsub title: \"a # \\\"b\\\"\"\n\n\
                 'quoted key': 'it''s'\nempty:\norder: 2\nurl: https://example.com/#x\n\
                 tags: [a, b]\nlong: goes\n  on\n"
            ),
            [
                text("title", "Main: it's a page"),
                text("sub title", "a # \"b\""),
                text("quoted key", "it's"),
                text("empty", ""),
                text("order", "2"),
                text("url", "https://example.com/#x"),
                code("tags", "[a, b]"),
                text("long", "goes on"),
            ]
        );
    }

    #[test]
    fn yaml_blocks_of_text_and_nested_values() {
        assert_eq!(
            read(
                MetadataKind::Yaml,
                "kept: |\n  one\n    two\nfolded: >-\n  one\n  two\n\n  three\n\
                 list:\n- a\n- b: 1\nmap:\n  key: 1\n  other:\n    - x\nlast: 1\n"
            ),
            [
                text("kept", "one\n  two"),
                text("folded", "one two\nthree"),
                nested("list", "- a\n- b: 1"),
                nested("map", "key: 1\nother:\n  - x"),
                text("last", "1"),
            ]
        );
    }

    #[test]
    fn what_is_not_a_list_of_keys_has_no_entries() {
        for source in [
            "- a\n- b\n",
            "just text\n",
            "a: 1\nnot a key\n",
            "",
            "a:b\n",
        ] {
            assert_eq!(read(MetadataKind::Yaml, source), [], "{source:?}");
        }
        assert_eq!(read(MetadataKind::Toml, "what is this\n"), []);
    }

    #[test]
    fn toml_values_and_sections() {
        assert_eq!(
            read(
                MetadataKind::Toml,
                "title = \"A \\\"b\\\" # c\" # comment\npath = 'C:\\x'\ndate = 2026-01-02\n\
                 tags = [\"a\"]\nmany = [\n  1,\n]\ntext = \"\"\"\nkey = 1\nend\"\"\"\n\n\
                 [extra]\nmenu = true\n\n[[items]]\nid = 1\n"
            ),
            [
                text("title", "A \"b\" # c"),
                text("path", "C:\\x"),
                text("date", "2026-01-02"),
                code("tags", "[\"a\"]"),
                nested("many", "[\n  1,\n]"),
                text("text", "key = 1\nend"),
                // Keys after a section belong to it.
                nested("extra", "menu = true"),
                nested("items", "id = 1"),
            ]
        );
    }
}
