//! Data in Markdown.

/// `text` as a piece of a line of Markdown that shows just what it says. Most texts stay as they are,
/// as an agent reads the Markdown itself: `snake_case`, `-5` and `a (b)` need nothing.
pub fn escape(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    let line: Vec<_> = words.join(" ").chars().collect();
    let mut escaped = String::with_capacity(text.len());
    let is_word = |at: Option<usize>| {
        at.and_then(|at| line.get(at))
            .is_some_and(|it| it.is_alphanumeric())
    };
    let start = beginning(&line);
    for (at, letter) in line.iter().enumerate() {
        let next = line.get(at + 1);
        let needs = match letter {
            '\\' => next.is_none_or(char::is_ascii_punctuation),
            '`' | '*' | '[' | ']' | '<' | '|' | '~' | '$' => true,
            // Inside of a word it means nothing.
            '_' => !(is_word(at.checked_sub(1)) && is_word(Some(at + 1))),
            // `&amp;`, but not `R&D`.
            '&' => line[at + 1..]
                .iter()
                .find(|it| !it.is_ascii_alphanumeric() && **it != '#')
                .is_some_and(|it| *it == ';'),
            _ => Some(at) == start,
        };
        if needs {
            escaped.push('\\');
        }
        escaped.push(*letter);
    }
    escaped
}

/// Where the mark is by which the line would begin a heading, a list, a quote or a rule.
fn beginning(line: &[char]) -> Option<usize> {
    let is_end = |at: usize| line.get(at).is_none_or(|it| *it == ' ');
    match line.first()? {
        '#' | '>' | '=' => Some(0),
        '-' | '+' if is_end(1) || line[1] == '-' => Some(0),
        '0'..='9' => {
            let dot = line.iter().position(|it| !it.is_ascii_digit())?;
            (matches!(line[dot], '.' | ')') && is_end(dot + 1)).then_some(dot)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn what_means_nothing_stays() {
        for text in [
            "snake_case_name",
            "-5",
            "+420 123",
            "1.5",
            "a (b), c: d; 50 %!",
            "C:\\code",
            "R&D",
            "10. 11.",
        ] {
            let expected = text.replace("10.", "10\\.");
            assert_eq!(escape(text), expected);
        }
        assert_eq!(escape(" two\n  lines\t"), "two lines");
    }
}

#[cfg(test)]
mod properties {
    use markdown::{ParseOptions, mdast::Node, to_mdast};
    use proptest::prelude::*;

    use super::escape;

    proptest! {
        /// Read by the parser of the kit, it is one paragraph with the same letters.
        #[test]
        fn it_shows_what_it_says(
            text in prop_oneof![
                "[-+#>=*_~`$|<>&;\\[\\]().!:\\\\ 0-9a-c]{1,16}",
                "\\PC{1,16}",
            ]
        ) {
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            prop_assume!(!line.is_empty());
            let mut options = ParseOptions::gfm();
            options.constructs.math_text = true;
            options.constructs.math_flow = true;
            let tree = to_mdast(&escape(&text), &options).unwrap();
            let blocks = tree.children().unwrap();
            prop_assert!(matches!(&blocks[..], [Node::Paragraph(_)]), "{blocks:?}");
            prop_assert_eq!(tree.to_string(), line);
        }
    }
}
