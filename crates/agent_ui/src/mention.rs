//! Files named in a message: `@src/main.rs`, `@src/main.rs#L10-20` and `@"with a space.txt"`.
//!
//! A message is text with these. To the agent they go as links to the files, and the transcript
//! shows them as links too.

use std::{
    borrow::Cow,
    ops::Range,
    path::{Path, PathBuf},
};

use bridge::session::{ContentBlock, ResourceLink};
use url::Url;

/// A file or a folder named in a text.
#[derive(Debug, Clone, PartialEq)]
struct Mention {
    /// Where it is, with its `@`.
    range: Range<usize>,
    /// The path as it is written.
    path: String,
    /// The lines, such as `L10-20`.
    lines: Option<String>,
}

/// Something that is being written and can be completed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Typed {
    /// A file: what is written of it, and where that is with its `@`.
    File(Range<usize>, String),
    /// A command, with its `/`.
    Command(Range<usize>, String),
    /// The command is written and its arguments are not.
    Arguments(String),
}

/// Whether a mention can start after what is `before` it.
fn can_start(before: &str) -> bool {
    before
        .chars()
        .next_back()
        .is_none_or(|before| before.is_whitespace() || "([{\"'".contains(before))
}

/// Whether `text` names lines: `L10` or `L10-20` or `L10-L20`.
fn is_lines(text: &str) -> bool {
    let is_number =
        |text: &str| !text.is_empty() && text.bytes().all(|of| of.is_ascii_digit());
    let Some(rest) = text.strip_prefix('L') else {
        return false;
    };
    match rest.split_once('-') {
        Some((from, to)) => {
            is_number(from) && is_number(to.strip_prefix('L').unwrap_or(to))
        }
        None => is_number(rest),
    }
}

/// What looks like a mention in `text`, and `is_there` knows its path.
fn mentions(text: &str, is_there: impl Fn(&str) -> bool) -> Vec<Mention> {
    let mut found: Vec<Mention> = Vec::new();
    for (start, _) in text.match_indices('@') {
        let inside = found.last().is_some_and(|last| last.range.end > start);
        if inside || !can_start(&text[..start]) {
            continue;
        }
        let rest = &text[start + 1..];
        let (written, len) = match rest.strip_prefix('"') {
            Some(quoted) => match quoted.find(['"', '\n']) {
                Some(end) if quoted[end..].starts_with('"') => {
                    (&quoted[..end], end + 2)
                }
                _ => continue,
            },
            None => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                (&rest[..end], end)
            }
        };
        let is_quoted = rest.starts_with('"');
        let mut written = written;
        let mut len = len;
        loop {
            let (path, lines) = match written.rsplit_once('#') {
                Some((path, lines)) if is_lines(lines) => (path, Some(lines)),
                _ => (written, None),
            };
            if !path.is_empty() && is_there(path) {
                found.push(Mention {
                    range: start..start + 1 + len,
                    path: path.to_string(),
                    lines: lines.map(str::to_string),
                });
                break;
            }
            // The end of a sentence is not of the file.
            let shorter = written.strip_suffix([
                '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'',
            ]);
            match shorter.filter(|_| !is_quoted) {
                Some(shorter) => {
                    written = shorter;
                    len = shorter.len();
                }
                None => break,
            }
        }
    }
    found
}

/// The address of the file at `path`, which is absolute.
fn address(path: &Path, is_folder: bool, lines: Option<&str>) -> Option<String> {
    let url = if is_folder {
        Url::from_directory_path(path)
    } else {
        Url::from_file_path(path)
    };
    let mut url = url.ok()?;
    url.set_fragment(lines);
    // They would end the link in Markdown.
    Some(url.as_str().replace('(', "%28").replace(')', "%29"))
}

/// A mention as it is written in a message, `path` with its lines.
pub(crate) fn written(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// `text` for the agent. The files of the project at `cwd` it names are links.
pub(crate) fn blocks(
    text: &str,
    cwd: &Path,
    is_there: impl Fn(&Path) -> bool,
) -> Vec<ContentBlock> {
    let mut blocks = Vec::new();
    let mut rest = 0;
    for mention in mentions(text, |path| is_there(&cwd.join(path))) {
        let Mention { range, path, lines } = mention;
        let lines = lines.as_deref();
        let Some(uri) = address(&cwd.join(&path), path.ends_with('/'), lines) else {
            continue;
        };
        if rest < range.start {
            blocks.push(ContentBlock::text(&text[rest..range.start]));
        }
        rest = range.end;
        let lines = lines.map(|lines| format!("#{lines}")).unwrap_or_default();
        blocks.push(ContentBlock::ResourceLink(ResourceLink {
            uri,
            name: format!("{path}{lines}"),
            ..ResourceLink::default()
        }));
    }
    if rest < text.len() {
        blocks.push(ContentBlock::text(&text[rest..]));
    }
    blocks
}

const SPECIAL: [char; 7] = ['\\', '[', ']', '*', '_', '`', '<'];

/// A link in Markdown that is shown as the mention `name`.
fn link(name: &str, uri: &str) -> String {
    let mut link = String::from("[@");
    for letter in name.chars() {
        if SPECIAL.contains(&letter) {
            link.push('\\');
        }
        link.push(letter);
    }
    link.push_str(&format!("]({uri})"));
    link
}

/// A linked file of a message of the user as Markdown; `None` for what is no file.
pub(crate) fn linked(file: &ResourceLink) -> Option<String> {
    file.uri
        .starts_with("file:")
        .then(|| link(&file.name, &file.uri))
}

/// A text of the user from the history as Markdown. The bridge writes the files it was given as
/// mentions with their whole paths; those are links again.
pub(crate) fn from_history<'a>(text: &'a str, cwd: &Path) -> Cow<'a, str> {
    // Whether they are there is not looked up: there can be thousands of messages.
    let is_path = |path: &str| {
        let is_end = path.ends_with(['.', ',', ';', ':', '!', '?'])
            || (path.ends_with(')') && !path.contains('('));
        path.starts_with('/') && path.len() > 1 && !is_end
    };
    let found = mentions(text, is_path);
    if found.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut shown = String::new();
    let mut rest = 0;
    for Mention { range, path, lines } in found {
        let is_folder = path.ends_with('/');
        let file = Path::new(&path);
        let Some(uri) = address(file, is_folder, lines.as_deref()) else {
            continue;
        };
        let own = file.strip_prefix(cwd).ok().map(|own| {
            let slash = if is_folder { "/" } else { "" };
            format!("{}{slash}", own.display())
        });
        let name = own.filter(|own| own.len() > 1).unwrap_or(path);
        let lines = lines.map(|lines| format!("#{lines}")).unwrap_or_default();
        shown.push_str(&text[rest..range.start]);
        shown.push_str(&link(&format!("{name}{lines}"), &uri));
        rest = range.end;
    }
    shown.push_str(&text[rest..]);
    Cow::Owned(shown)
}

/// The text the user had written of the Markdown of a message: its links are mentions again.
pub(crate) fn as_written(markdown: &str) -> String {
    let mut text = String::new();
    let mut rest = markdown;
    while let Some(start) = rest.find("[@") {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let Some((name, len)) = linked_name(rest) else {
            text.push_str("[@");
            rest = &rest[2..];
            continue;
        };
        text.push_str(&written(&name));
        rest = &rest[len..];
    }
    text.push_str(rest);
    text
}

/// The name in the link `text` starts with, and how long the link is.
fn linked_name(text: &str) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut letters = text.char_indices().skip(2);
    let end = loop {
        match letters.next()? {
            (_, '\\') => name.push(letters.next()?.1),
            (at, ']') => break at,
            (_, '\n') => return None,
            (_, letter) => name.push(letter),
        }
    };
    let address = text[end..].strip_prefix("](file:")?;
    let close = address.find(')')?;
    Some((name, end + "](file:".len() + close + 1))
}

/// What is being written before the caret at `caret`.
pub(crate) fn typed(text: &str, caret: usize) -> Option<Typed> {
    let before = text.get(..caret)?;
    if let Some(command) = before.strip_prefix('/') {
        if let Some((name, arguments)) = command.split_once(char::is_whitespace) {
            let has_none =
                arguments.trim().is_empty() && text[caret..].trim().is_empty();
            if has_none {
                return Some(Typed::Arguments(name.to_string()));
            }
        } else {
            return Some(Typed::Command(0..caret, command.to_string()));
        }
    }
    let start = before.rfind('@')?;
    if !can_start(&before[..start]) {
        return None;
    }
    let written = &before[start + 1..];
    let path = match written.strip_prefix('"') {
        Some(quoted) if !quoted.contains(['"', '\n']) => quoted,
        None if !written.contains(char::is_whitespace) => written,
        _ => return None,
    };
    Some(Typed::File(start..caret, path.to_string()))
}

/// Where the files `text` names are in it, as far as they are there.
pub fn mentioned(
    text: &str,
    cwd: &Path,
    is_there: impl Fn(&Path) -> bool,
) -> Vec<Range<usize>> {
    mentions(text, |path| is_there(&cwd.join(path)))
        .into_iter()
        .map(|mention| mention.range)
        .collect()
}

/// The path of a file of the project at `cwd` as a mention has it.
pub(crate) fn short_path(path: &Path, cwd: &Path, is_folder: bool) -> String {
    let path: PathBuf = match path.strip_prefix(cwd) {
        Ok(own) if own.as_os_str().is_empty() => PathBuf::from("."),
        Ok(own) => own.to_path_buf(),
        Err(_) => path.to_path_buf(),
    };
    let slash = if is_folder { "/" } else { "" };
    format!("{}{slash}", path.display())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use bridge::session::ContentBlock;

    use super::{
        Typed, as_written, blocks, from_history, linked, mentioned, short_path,
        typed, written,
    };

    const CWD: &str = "/work";

    fn is_there(path: &Path) -> bool {
        ["/work/src/a.rs", "/work/my file_1.txt", "/work/src/"]
            .map(Path::new)
            .contains(&path)
    }

    /// The blocks as text, a link as its name and address.
    fn sent(text: &str) -> Vec<String> {
        let block = |block| match block {
            ContentBlock::Text(text) => text.text,
            ContentBlock::ResourceLink(link) => {
                format!("{} {}", link.name, link.uri)
            }
            other => panic!("{other:?}"),
        };
        let blocks = blocks(text, Path::new(CWD), is_there);
        blocks.into_iter().map(block).collect()
    }

    #[test]
    fn files_are_links_for_the_agent() {
        assert_eq!(
            sent("Look at @src/a.rs#L3-7, then (@src/a.rs). And @src/"),
            [
                "Look at ",
                "src/a.rs#L3-7 file:///work/src/a.rs#L3-7",
                ", then (",
                "src/a.rs file:///work/src/a.rs",
                "). And ",
                "src/ file:///work/src/",
            ]
        );
        assert_eq!(
            sent("@\"my file_1.txt#L2\"!"),
            ["my file_1.txt#L2 file:///work/my%20file_1.txt#L2", "!"]
        );
        for text in ["me@src/a.rs", "@types/node", "@", "a @\"b", "@\"src/a.rs"] {
            assert_eq!(sent(text), [text], "no file is named");
        }
    }

    #[test]
    fn a_message_is_shown_with_links_and_can_be_written_again() {
        let text = "Ask @\"my file_1.txt#L2\" and @src/a.rs [x]";
        let shown: String = blocks(text, Path::new(CWD), is_there)
            .iter()
            .map(|block| match block {
                ContentBlock::ResourceLink(link) => linked(link).unwrap(),
                other => other.as_text().unwrap().to_string(),
            })
            .collect();
        assert_eq!(
            shown,
            "Ask [@my file\\_1.txt#L2](file:///work/my%20file_1.txt#L2) and \
             [@src/a.rs](file:///work/src/a.rs) [x]"
        );
        assert_eq!(as_written(&shown), text);
        assert_eq!(as_written("a [@b] [@c](d) é"), "a [@b] [@c](d) é");
    }

    #[test]
    fn mentions_from_the_history_are_links() {
        let cwd = Path::new(CWD);
        assert_eq!(
            from_history("See @/work/src/a.rs#L3 and @/etc/(x).", cwd),
            "See [@src/a.rs#L3](file:///work/src/a.rs#L3) and \
             [@/etc/(x)](file:///etc/%28x%29)."
        );
        assert_eq!(from_history("@types/node @ me", cwd), "@types/node @ me");
    }

    #[test]
    fn what_is_being_written_is_found_at_the_caret() {
        let file = |range, path: &str| Some(Typed::File(range, path.to_string()));
        assert_eq!(typed("see @src/m", 10), file(4..10, "src/m"));
        assert_eq!(typed("see @src/m", 6), file(4..6, "s"));
        assert_eq!(typed("@\"my f", 6), file(0..6, "my f"));
        assert_eq!(typed("see @src ", 9), None);
        assert_eq!(typed("a@b", 3), None);
        assert_eq!(
            typed("/com", 4),
            Some(Typed::Command(0..4, "com".to_string()))
        );
        assert_eq!(
            typed("/compact ", 9),
            Some(Typed::Arguments("compact".to_string()))
        );
        assert_eq!(typed("/compact @a", 11), file(9..11, "a"));
        assert_eq!(typed("a /com", 6), None);
        assert_eq!(typed("é", 1), None, "not in the middle of a letter");
    }

    #[test]
    fn places_and_paths_are_written_short() {
        let cwd = Path::new(CWD);
        assert_eq!(
            mentioned("é @src/a.rs @src/", cwd, is_there),
            [3..12, 13..18]
        );
        assert_eq!(short_path(Path::new("/work/a b"), cwd, false), "a b");
        assert_eq!(short_path(Path::new("/other"), cwd, true), "/other/");
        assert_eq!(written("a b"), "@\"a b\"");
    }
}
