//! Addresses in a text, which nobody has marked as links.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:(?:https?|ftp|file|ssh|git)://|mailto:)[^\s<>"'`{}|\\^│┃]+"#)
        .expect("the expression is right")
});

/// The address that has the byte at that place in it.
pub(crate) fn address_at(text: &str, at: usize) -> Option<Range<usize>> {
    let found = ADDRESS.find_iter(text).map(|it| {
        let end = it.start() + trimmed(it.as_str()).len();
        it.start()..end
    });
    found.into_iter().find(|it| it.contains(&at))
}

/// Without what belongs to the sentence around it.
fn trimmed(address: &str) -> &str {
    let mut address = address;
    while let Some(last) = address.chars().next_back() {
        let is_extra = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            // One that was opened in the address is a part of it.
            ')' => address.matches('(').count() < address.matches(')').count(),
            ']' => address.matches('[').count() < address.matches(']').count(),
            _ => false,
        };
        if !is_extra {
            break;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str, at: usize) -> Option<&str> {
        address_at(text, at).map(|it| &text[it])
    }

    #[test]
    fn an_address_is_without_the_sentence_around_it() {
        let text = "see (https://a.cz/b_(c)?d=1), or http://x.y.";
        assert_eq!(address(text, 6), Some("https://a.cz/b_(c)?d=1"));
        assert_eq!(address(text, 40), Some("http://x.y"));
        assert_eq!(address(text, 0), None);
        assert_eq!(address(text, 28), None);
    }

    #[test]
    fn what_has_no_scheme_is_no_address() {
        assert_eq!(address("example.com/a", 3), None);
    }
}
