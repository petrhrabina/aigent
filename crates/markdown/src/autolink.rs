//! Links for web and e-mail addresses written without any syntax, as the
//! autolink extension of GitHub Flavored Markdown makes them.

use std::ops::Range;

use crate::model::{Block, BlockKind, Inline, Link};

/// An address in a text.
#[derive(Debug, PartialEq, Eq)]
struct Address {
    range: Range<usize>,
    destination: String,
}

/// Turns the addresses in the text of `blocks` into links.
pub(crate) fn link_blocks(blocks: &mut [Block]) {
    for block in blocks {
        match &mut block.kind {
            BlockKind::Paragraph(inlines) => link_inlines(inlines),
            BlockKind::Heading(heading) => link_inlines(&mut heading.content),
            BlockKind::Table(table) => {
                let rows = std::iter::once(&mut table.header)
                    .chain(&mut table.rows)
                    .chain(&mut table.footer);
                for cell in rows.flat_map(|row| &mut row.cells) {
                    link_inlines(&mut cell.content);
                    link_blocks(&mut cell.blocks);
                }
            }
            _ => link_blocks(block.children_mut()),
        }
    }
}

/// Turns the addresses in the text of `inlines` into links. Code, math, images
/// and links stay as they are.
pub(crate) fn link_inlines(inlines: &mut Vec<Inline>) {
    let mut before = None;
    let mut linked = Vec::with_capacity(inlines.len());
    for mut inline in inlines.drain(..) {
        // What the syntax before a text ends with, as far as it matters here.
        let after = match &mut inline {
            Inline::Text(text) => {
                let after = text.chars().next_back();
                push_text(std::mem::take(text), before, &mut linked);
                before = after;
                continue;
            }
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children) => {
                link_inlines(children);
                Some('*')
            }
            Inline::Styled(_, children) => {
                link_inlines(children);
                Some('>')
            }
            Inline::Code(_) => Some('`'),
            Inline::Math { .. } => Some('$'),
            Inline::Link(_) | Inline::Image(_) => Some(')'),
            Inline::FootnoteReference(_) => Some(']'),
            Inline::SoftBreak | Inline::HardBreak => None,
        };
        before = after;
        linked.push(inline);
    }
    *inlines = linked;
}

/// Adds `text`, which follows the character `before`, with its addresses as
/// links.
fn push_text(text: String, before: Option<char>, out: &mut Vec<Inline>) {
    let addresses = addresses(&text, before);
    if addresses.is_empty() {
        out.push(Inline::Text(text));
        return;
    }
    let mut end = 0;
    for Address { range, destination } in addresses {
        if end < range.start {
            out.push(Inline::Text(text[end..range.start].to_string()));
        }
        end = range.end;
        out.push(Inline::Link(Link {
            destination,
            title: None,
            content: vec![Inline::Text(text[range].to_string())],
            autolink: true,
        }));
    }
    if end < text.len() {
        out.push(Inline::Text(text[end..].to_string()));
    }
}

/// Whether `text` ends inside a web address, so that what follows belongs to
/// the address whatever it means in Markdown.
pub(crate) fn ends_in_web_address(text: &str) -> bool {
    /// A longer word is not looked through again and again for every piece.
    const MAX_WORD: usize = 2048;
    let start = text
        .char_indices()
        .rev()
        .take_while(|(index, c)| text.len() - index <= MAX_WORD && !ends_address(*c))
        .last();
    let Some((start, _)) = start else {
        return false;
    };
    let before = text[..start].chars().next_back();
    let word = &text[start..];
    candidates(word).any(|(at, kind)| {
        let before = word[..at].chars().next_back().or(before);
        kind != Kind::Email && web_address(word, at, kind, before).is_some()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `http://` or `https://`, with the length of it.
    Scheme(usize),
    /// `www.`
    Www,
    /// An `@`.
    Email,
}

/// The places in `text` where an address may start or, for an e-mail address,
/// has its `@`.
fn candidates(text: &str) -> impl Iterator<Item = (usize, Kind)> + '_ {
    let starts_with = |at: usize, prefix: &str| {
        text.as_bytes()
            .get(at..at + prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    text.bytes().enumerate().filter_map(move |(at, byte)| {
        let kind = match byte {
            b'h' | b'H' if starts_with(at, "https://") => Kind::Scheme(8),
            b'h' | b'H' if starts_with(at, "http://") => Kind::Scheme(7),
            b'w' if text[at..].starts_with("www.") => Kind::Www,
            b'@' => Kind::Email,
            _ => return None,
        };
        Some((at, kind))
    })
}

fn addresses(text: &str, before: Option<char>) -> Vec<Address> {
    let mut found: Vec<Address> = Vec::new();
    // Up to where the text is known to have no other address.
    let mut end = 0;
    // The same for one that starts with `www.`.
    let mut www_end = 0;
    for (at, kind) in candidates(text) {
        if at < end || (kind == Kind::Www && at < www_end) {
            continue;
        }
        let address = if kind == Kind::Email {
            email_address(text, end, at, before)
        } else {
            let before = text[..at].chars().next_back().or(before);
            web_address(text, at, kind, before)
        };
        if let Some(address) = address {
            end = address.range.end;
            found.push(address);
        } else if kind == Kind::Email {
            end = at + 1;
        } else if kind == Kind::Www {
            www_end = at + domain(&text[at..]).len();
        }
    }
    found
}

/// The web address that starts at `at`, after the character `before`.
fn web_address(
    text: &str,
    at: usize,
    kind: Kind,
    before: Option<char>,
) -> Option<Address> {
    let (host, scheme) = match kind {
        // GitHub also takes an address in quotes or square brackets.
        Kind::Scheme(length) if !before.is_some_and(|c| c.is_alphanumeric()) => {
            (at + length, "")
        }
        Kind::Www
            if before.is_none_or(|c| {
                c.is_whitespace() || matches!(c, '*' | '_' | '~' | '(')
            }) =>
        {
            (at + "www.".len(), "http://")
        }
        _ => return None,
    };
    let rest = &text[host..];
    let domain = domain(rest).trim_end_matches(['.', '_']);
    // `http://localhost:3000` is an address, `www.rs` is a file.
    if !domain.starts_with(|c: char| c.is_alphanumeric())
        || (kind == Kind::Www && !domain.contains('.'))
        || domain.rsplit('.').take(2).any(|label| label.contains('_'))
    {
        return None;
    }
    let end = rest.find(ends_address).unwrap_or(rest.len());
    let end = host + trim_end(&rest[..end]).len();
    Some(Address {
        range: at..end,
        destination: format!("{scheme}{}", &text[at..end]),
    })
}

/// The characters at the start of `text` that can be in a domain.
fn domain(text: &str) -> &str {
    text.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .map_or(text, |end| &text[..end])
}

/// Whether a web address ends in front of `c`.
fn ends_address(c: char) -> bool {
    c.is_whitespace() || c.is_control() || c == '<'
}

/// Cuts off the punctuation of the sentence around `address`.
fn trim_end(mut address: &str) -> &str {
    let count = |bracket: char| address.matches(bracket).count();
    let mut round = count(')').saturating_sub(count('('));
    let mut square = count(']').saturating_sub(count('['));
    while let Some(last) = address.chars().next_back() {
        let end = address.len() - last.len_utf8();
        let end = match last {
            '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"' | '…'
            | '“' | '”' | '„' | '‘' | '’' | '»' | '«' => end,
            ')' if round > 0 => {
                round -= 1;
                end
            }
            ']' if square > 0 => {
                square -= 1;
                end
            }
            ';' => {
                // What looks like an entity is none of the address.
                let name = address[..end]
                    .trim_end_matches(|c: char| c.is_ascii_alphanumeric());
                if name.len() == end || !name.ends_with('&') {
                    return address;
                }
                name.len() - 1
            }
            _ => return address,
        };
        address = &address[..end];
    }
    address
}

/// The e-mail address with its `@` at `at` that starts at `from` or later.
fn email_address(
    text: &str,
    from: usize,
    at: usize,
    before: Option<char>,
) -> Option<Address> {
    let name = text[from..at]
        .trim_end_matches(|c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')
        })
        .len()
        + from;
    if name == at {
        return None;
    }
    let mut start = name;
    match text[..name].chars().next_back().or(before) {
        Some(':') => {
            const SCHEME: &str = "mailto:";
            let scheme = name.checked_sub(SCHEME.len())?;
            if scheme < from || !text.get(scheme..name)?.eq_ignore_ascii_case(SCHEME)
            {
                return None;
            }
            start = scheme;
        }
        // A part of a path, of a word or of another address.
        Some(c) if c.is_alphanumeric() || matches!(c, '/' | '@') => return None,
        _ => {}
    }
    let rest = &text[at + 1..];
    let domain = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .map_or(rest, |end| &rest[..end]);
    // `git@host.example:project` names a repository.
    let after = &rest[domain.len()..];
    let domain = domain.trim_end_matches('.');
    let is_path = after.starts_with(['/', '@'])
        || after
            .strip_prefix(':')
            .is_some_and(|path| path.starts_with(|c: char| c.is_alphanumeric()));
    // Not the version in `package@1.2.3`.
    if is_path
        || !domain.ends_with(|c: char| c.is_ascii_alphabetic())
        || !domain.contains('.')
        || domain.split('.').any(str::is_empty)
        || is_pixel_ratio(domain)
    {
        return None;
    }
    let range = start..at + 1 + domain.len();
    let destination = format!("mailto:{}", &text[name..range.end]);
    Some(Address { range, destination })
}

/// Whether what follows an `@` is the rest of the name of a picture for dense
/// screens: `icon@2x.png`.
fn is_pixel_ratio(domain: &str) -> bool {
    domain
        .split('.')
        .next()
        .and_then(|label| label.strip_suffix('x'))
        .is_some_and(|ratio| {
            !ratio.is_empty() && ratio.bytes().all(|byte| byte.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, plain_text};

    /// The links of a text as `[text](destination)`, or only `[text]` where
    /// both are the same, among the rest of it.
    fn linked(source: &str) -> String {
        fn write(inlines: &[Inline], out: &mut String) {
            for inline in inlines {
                match inline {
                    Inline::Link(link) => {
                        let text = plain_text(&link.content);
                        out.push_str(&format!("[{text}]"));
                        if link.destination != text {
                            out.push_str(&format!("({})", link.destination));
                        }
                    }
                    Inline::Emphasis(children)
                    | Inline::Strong(children)
                    | Inline::Strikethrough(children)
                    | Inline::Styled(_, children) => {
                        out.push('{');
                        write(children, out);
                        out.push('}');
                    }
                    other => out.push_str(&plain_text(std::slice::from_ref(other))),
                }
            }
        }
        let mut out = String::new();
        for block in &parse(source).blocks {
            match &block.kind {
                BlockKind::Paragraph(inlines) => write(inlines, &mut out),
                BlockKind::Heading(heading) => write(&heading.content, &mut out),
                other => panic!("unexpected {other:?}"),
            }
        }
        out
    }

    fn check(cases: &[(&str, &str)]) {
        for (source, expected) in cases {
            assert_eq!(linked(source), *expected, "{source}");
        }
    }

    fn check_plain(sources: &[&str]) {
        for source in sources {
            assert_eq!(linked(source), *source);
        }
    }

    /// The examples of <https://github.github.com/gfm/#autolinks-extension->.
    #[test]
    fn examples_of_the_specification() {
        check(&[
            (
                "www.commonmark.org",
                "[www.commonmark.org](http://www.commonmark.org)",
            ),
            (
                "Visit www.commonmark.org/help for more information.",
                "Visit [www.commonmark.org/help](http://www.commonmark.org/help) for more information.",
            ),
            (
                "Visit www.commonmark.org.",
                "Visit [www.commonmark.org](http://www.commonmark.org).",
            ),
            (
                "Visit www.commonmark.org/a.b.",
                "Visit [www.commonmark.org/a.b](http://www.commonmark.org/a.b).",
            ),
            (
                "www.google.com/search?q=Markup+(business)",
                "[www.google.com/search?q=Markup+(business)](http://www.google.com/search?q=Markup+(business))",
            ),
            (
                "www.google.com/search?q=Markup+(business)))",
                "[www.google.com/search?q=Markup+(business)](http://www.google.com/search?q=Markup+(business))))",
            ),
            (
                "(www.google.com/search?q=Markup+(business))",
                "([www.google.com/search?q=Markup+(business)](http://www.google.com/search?q=Markup+(business)))",
            ),
            (
                "www.google.com/search?q=(business))+ok",
                "[www.google.com/search?q=(business))+ok](http://www.google.com/search?q=(business))+ok)",
            ),
            (
                "www.google.com/search?q=commonmark&hl=en",
                "[www.google.com/search?q=commonmark&hl=en](http://www.google.com/search?q=commonmark&hl=en)",
            ),
            (
                "www.google.com/search?q=commonmark&hl;",
                "[www.google.com/search?q=commonmark](http://www.google.com/search?q=commonmark)&hl;",
            ),
            (
                "www.commonmark.org/he<lp",
                "[www.commonmark.org/he](http://www.commonmark.org/he)<lp",
            ),
            ("http://commonmark.org", "[http://commonmark.org]"),
            (
                "(Visit https://encrypted.google.com/search?q=Markup+(business))",
                "(Visit [https://encrypted.google.com/search?q=Markup+(business)])",
            ),
            ("foo@bar.baz", "[foo@bar.baz](mailto:foo@bar.baz)"),
            (
                "hello@mail+xyz.example isn't valid, but hello+xyz@mail.example is.",
                "hello@mail+xyz.example isn't valid, but [hello+xyz@mail.example](mailto:hello+xyz@mail.example) is.",
            ),
            ("a.b-c_d@a.b", "[a.b-c_d@a.b](mailto:a.b-c_d@a.b)"),
            ("a.b-c_d@a.b.", "[a.b-c_d@a.b](mailto:a.b-c_d@a.b)."),
            ("a.b-c_d@a.b-", "a.b-c_d@a.b-"),
            ("a.b-c_d@a.b_", "a.b-c_d@a.b_"),
            ("mailto:foo@bar.baz", "[mailto:foo@bar.baz]"),
            ("mailto:a.b-c_d@a.b.", "[mailto:a.b-c_d@a.b]."),
            ("mailto:a.b-c_d@a.b-", "mailto:a.b-c_d@a.b-"),
        ]);
    }

    #[test]
    fn punctuation_around_an_address_is_not_a_part_of_it() {
        check(&[
            (
                "Is it https://a.example/b?!",
                "Is it [https://a.example/b]?!",
            ),
            ("\"https://a.example\",", "\"[https://a.example]\","),
            ("„https://a.example/č“", "„[https://a.example/č]“"),
            ("[https://a.example/x[1]]", "[[https://a.example/x[1]]]"),
            ("https://a.example…", "[https://a.example]…"),
            ("HTTPS://A.EXAMPLE", "[HTTPS://A.EXAMPLE]"),
            ("http://localhost:5601/a", "[http://localhost:5601/a]"),
            (
                "https://a.example\nhttps://b.example",
                "[https://a.example] [https://b.example]",
            ),
            ("# See https://a.example", "See [https://a.example]"),
        ]);
    }

    #[test]
    fn formatting_around_and_inside_an_address() {
        check(&[
            ("**https://a.example**", "{[https://a.example]}"),
            (
                "~~www.a.example~~",
                "{[www.a.example](http://www.a.example)}",
            ),
            (
                "https://a.example/_next_/b__c__d/*x*/y.",
                "[https://a.example/_next_/b__c__d/*x*/y].",
            ),
            (
                "https://a.example/?$filter=a&amp;_b_=c&$top=5",
                "[https://a.example/?$filter=a&_b_=c&$top=5]",
            ),
            ("https://a.example _b_", "[https://a.example] {b}"),
            ("https://a.example/_b c_", "[https://a.example/]{b c}"),
            ("[a](https://a.example)_b_", "[a](https://a.example){b}"),
            ("_a_b", "_a_b"),
        ]);
    }

    #[test]
    fn code_links_and_math_stay() {
        check(&[
            ("`https://a.example`", "https://a.example"),
            ("$https://a.example$", "https://a.example"),
            (
                "[www.b.example/_c_](https://a.example)",
                "[www.b.example/c](https://a.example)",
            ),
            (
                "<a href=\"https://a.example\">me@b.example</a>",
                "[me@b.example](https://a.example)",
            ),
            ("<https://a.example>", "[https://a.example]"),
        ]);
        let code = parse("```\nhttps://a.example\n```\n");
        assert!(matches!(code.blocks[0].kind, BlockKind::CodeBlock(_)));
    }

    #[test]
    fn other_words_are_not_addresses() {
        check_plain(&[
            "README.md, main.rs and example.com",
            "www.rs and www. and awww.a.example",
            "http:// and https://. and https://${HOST}/a",
            "xhttps://a.example",
            "https://a_b.example and https://a.b_c",
            "icon@2x.png and react@18.2.0 and @scope/name@next",
            "git@host.example:me/project.git",
            "ssh://git@host.example/me/project.git",
            "a@b and @a.example and a@b..example and a@b.example/c",
        ]);
    }

    #[test]
    fn cells_items_and_html_have_links() {
        let source = "| a |\n|---|\n| https://a.example |\n\n- https://b.example\n\n<div>https://c.example</div>\n";
        let document = format!("{:?}", parse(source));
        assert_eq!(document.matches("autolink: true").count(), 3, "{document}");
    }

    #[test]
    fn long_input_takes_no_long_time() {
        let started = std::time::Instant::now();
        for piece in [
            "_b_/", ")", "www._", "a@", "&a;", "http://", "a.", "*b*_c_", "www.a_",
        ] {
            let source = format!("https://a.example/{}", piece.repeat(20_000));
            parse(&source);
            parse(&source["https://a.example/".len()..]);
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
