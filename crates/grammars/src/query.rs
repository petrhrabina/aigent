//! The queries of the release. They are written for the editor Helix, so the names of the colours
//! and of the languages are translated to those of the kit.

use std::borrow::Cow;
use std::io;
use std::path::Path;

use language::Language;

/// The queries of one language as the kit understands them.
#[derive(Debug, Default)]
pub(crate) struct Queries {
    pub highlights: String,
    pub injections: String,
}

/// The query with the names of the colours that the kit has.
pub(crate) fn coloured(query: &str) -> String {
    with_captures(query, colour)
}

impl Queries {
    pub fn read(folder: &Path, name: &str) -> io::Result<Self> {
        let highlights = read(folder, name, "highlights.scm")?;
        let injections = match read(folder, name, "injections.scm") {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            read => read?,
        };
        Ok(Self {
            highlights: coloured(&highlights),
            injections,
        })
    }

    /// Gives the languages in the injections the names that the kit has for them, and returns those
    /// languages. A place in a language that is not in the table is left out: most of the queries
    /// have one for the words `TODO` and `FIXME` in comments, and each pattern costs time when a file
    /// is opened.
    pub(crate) fn name_inside(
        &mut self,
        grammar: &tree_sitter::Language,
    ) -> Result<Vec<&'static Language>, tree_sitter::QueryError> {
        let query = tree_sitter::Query::new(grammar, &self.injections)?;
        let (mut kept, mut inside) = (String::new(), Vec::new());
        for pattern in 0..query.pattern_count() {
            let place = query.start_byte_for_pattern(pattern)
                ..query.end_byte_for_pattern(pattern);
            let text = &self.injections[place];
            let settings = query.property_settings(pattern).iter();
            let mut named = settings.filter(|it| &*it.key == "injection.language");
            let Some(name) = named.next().and_then(|it| it.value.as_deref()) else {
                // The text of the file names it.
                kept.push_str(text);
                kept.push('\n');
                continue;
            };
            let language = Language::called(name);
            let known = match language {
                Some(language) => language.kit_name(),
                // The kit has a grammar of its own for the text within a line.
                None if name == "markdown.inline" => "markdown_inline",
                None => continue,
            };
            let quoted = |name| format!("injection.language \"{name}\"");
            kept.push_str(&text.replace(&quoted(name), &quoted(known)));
            kept.push('\n');
            inside.extend(language);
        }
        self.injections = kept;
        Ok(inside)
    }
}

/// The text of a query with those it inherits from: `; inherits: ecma, jsx`.
fn read(folder: &Path, name: &str, file: &str) -> io::Result<String> {
    let text = fs::read_to_string(folder.join(name).join(file))?;
    let mut whole = String::with_capacity(text.len());
    for line in text.lines() {
        let words = line.trim_start().strip_prefix(';');
        let words = words.map(|it| it.trim_start_matches(';').trim_start());
        match words.and_then(|it| it.strip_prefix("inherits")) {
            Some(names) => {
                let names = names.trim_start_matches([' ', ':']).split(',');
                for name in names {
                    let name = name.trim().trim_matches(['(', ')']);
                    match read(folder, name, file) {
                        Ok(inherited) => whole.push_str(&inherited),
                        // Not each language has injections.
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            tracing::debug!(
                                name,
                                file,
                                "an inherited query is not there"
                            );
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            None => whole.push_str(line),
        }
        whole.push('\n');
    }
    Ok(whole)
}

/// The colours by the start of the name in Helix, the longest that fits holds. What is not here has
/// the same name in the kit, or one that begins with it: the kit takes `function.macro` for
/// `function`.
const COLOURS: &[(&str, &str)] = &[
    ("character", "string"),
    ("charset", "keyword"),
    ("comment.block.documentation", "comment.doc"),
    ("comment.documentation", "comment.doc"),
    ("comment.line.documentation", "comment.doc"),
    ("conditional", "keyword"),
    ("constant.builtin.boolean", "boolean"),
    ("constant.builtin.float", "number"),
    ("constant.builtin.integer", "number"),
    ("constant.builtin.numeric", "number"),
    ("constant.character", "string"),
    ("constant.character.escape", "string.escape"),
    ("constant.number", "number"),
    ("constant.numeric", "number"),
    ("constants.builtin.boolean", "boolean"),
    ("constants.numeric", "number"),
    ("diff.delta", "keyword"),
    ("diff.minus", "constant"),
    ("diff.plus", "string"),
    ("exception", "keyword"),
    ("field", "property"),
    ("float", "number"),
    ("identifier", "variable"),
    ("import", "keyword"),
    ("include", "keyword"),
    ("keyframes", "keyword"),
    ("markup.bold", "emphasis.strong"),
    ("markup.heading", "title"),
    ("markup.italic", "emphasis"),
    ("markup.link", "link_text"),
    ("markup.link.uri", "link_uri"),
    ("markup.link.url", "link_uri"),
    ("markup.list", "punctuation.list_marker"),
    ("markup.literal", "text.literal"),
    ("markup.quote", "emphasis"),
    ("markup.raw", "text.literal"),
    ("markup.reference", "link_text"),
    ("media", "keyword"),
    ("module", "type"),
    ("namespace", "type"),
    ("parameter", "variable"),
    ("return", "keyword"),
    ("special", "punctuation.special"),
    ("string.regexp", "string.regex"),
    ("string.special.uri", "link_uri"),
    ("string.special.url", "link_uri"),
    ("supports", "keyword"),
    ("variable.builtin", "variable.special"),
    ("variable.other.member", "property"),
];

/// The name of the kit for the colour that a query calls `name`.
fn colour(name: &str) -> Cow<'_, str> {
    let fits = |start: &str| {
        let rest = name.strip_prefix(start);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let known = COLOURS.iter().filter(|(start, _)| fits(start));
    match known.max_by_key(|(start, _)| start.len()) {
        // The kit takes one with a dot only whole.
        Some((_, colour)) if colour.contains('.') => Cow::Borrowed(*colour),
        // Two names of one pattern must not become one: what the query asks of the one would hold
        // for the other too.
        Some((_, colour)) => Cow::Owned(format!("{colour}.{name}")),
        None => Cow::Borrowed(name),
    }
}

/// The query with each `@name` as `rename` wants it. What is in a string or in a comment is left.
fn with_captures<'a>(
    query: &'a str,
    rename: impl Fn(&'a str) -> Cow<'a, str>,
) -> String {
    let mut made = String::with_capacity(query.len());
    let mut rest = query;
    while let Some(at) = rest.find(['"', ';', '@']) {
        made.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = match rest.as_bytes()[0] {
            b'"' => end_of_string(rest),
            b';' => rest.find('\n').unwrap_or(rest.len()),
            _ => {
                let is_name = |c: char| c.is_alphanumeric() || "_.-".contains(c);
                let name = rest[1..].find(|c| !is_name(c));
                let end = name.map_or(rest.len(), |end| end + 1);
                // One that begins with a line is only for the conditions of the query.
                if end > 1 && !rest[1..].starts_with('_') {
                    made.push('@');
                    made.push_str(&rename(&rest[1..end]));
                    rest = &rest[end..];
                    continue;
                }
                end
            }
        };
        made.push_str(&rest[..end]);
        rest = &rest[end..];
    }
    made.push_str(rest);
    made
}

/// The end of the string that `text` begins with, behind its quote.
fn end_of_string(text: &str) -> usize {
    let mut is_escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_colours_are_those_of_the_kit() {
        for (helix, kit) in [
            ("function.macro", "function.macro"),
            (
                "constant.numeric.integer",
                "number.constant.numeric.integer",
            ),
            ("constant.character.escape", "string.escape"),
            ("constant.character", "string.constant.character"),
            ("constant.builtin", "constant.builtin"),
            ("variable.builtin", "variable.special"),
            ("markup.heading.1", "title.markup.heading.1"),
            ("fielding", "fielding"),
        ] {
            assert_eq!(colour(helix), kit, "{helix}");
        }
    }

    #[test]
    fn only_captures_of_a_query_are_renamed() {
        let query = r#"; the @namespace of all
["@field" "\"@field"] @punctuation.special
((field) @field (#eq? @field "@field")) ; @field
(a) @_field"#;
        let renamed = r#"; the @namespace of all
["@field" "\"@field"] @punctuation.special
((field) @property.field (#eq? @property.field "@field")) ; @field
(a) @_field"#;
        assert_eq!(with_captures(query, colour), renamed);
    }

    #[test]
    fn a_query_begins_with_those_it_inherits_from() {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("ecma", "(a) @string\n"),
            ("js", "; inherits: ecma,none\n(b) @field"),
        ] {
            fs::create_dir(folder.path().join(name)).unwrap();
            fs::write(folder.path().join(name).join("highlights.scm"), text)
                .unwrap();
        }
        let queries = Queries::read(folder.path(), "js").unwrap();
        assert_eq!(queries.highlights, "(a) @string\n\n(b) @property.field\n");
        assert_eq!(queries.injections, "");
        let missing = Queries::read(folder.path(), "none").unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }
}
