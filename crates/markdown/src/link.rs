//! Classification of link destinations.

/// What a link destination points at, from the point of view of a preview.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// A web or mail URL (`http:`, `https:`, `mailto:` or protocol-relative
    /// `//host/...`) to hand to the operating system.
    External {
        /// The complete URL.
        url: String,
    },
    /// An anchor inside the current document (`#section`).
    Anchor {
        /// The fragment without the leading `#`, percent-decoded.
        fragment: String,
    },
    /// A file path, relative to the document or absolute, with an optional
    /// anchor inside the target (`../guide.md#install`). `file:` URLs are
    /// reported here as well.
    File {
        /// The path, percent-decoded, without query or fragment.
        path: String,
        /// The fragment without the leading `#`, percent-decoded.
        fragment: Option<String>,
    },
    /// A URL with a scheme the preview does not open itself (`ftp:`, `tel:`,
    /// `javascript:`, ...). The caller decides whether to open it at all.
    Other {
        /// The scheme in lower case, without the colon.
        scheme: String,
        /// The complete URL.
        url: String,
    },
    /// The destination is empty.
    Empty,
}

/// Classifies a link destination.
///
/// ```text
/// https://example.com      -> External
/// mailto:a@example.com     -> External
/// #install                 -> Anchor { fragment: "install" }
/// docs/guide.md#install    -> File { path: "docs/guide.md", fragment: Some("install") }
/// file:///tmp/a%20b.md     -> File { path: "/tmp/a b.md", fragment: None }
/// tel:+420123              -> Other { scheme: "tel", .. }
/// ```
pub fn classify_link(destination: &str) -> LinkTarget {
    let destination = destination.trim();
    if destination.is_empty() {
        return LinkTarget::Empty;
    }
    if let Some(fragment) = destination.strip_prefix('#') {
        return LinkTarget::Anchor {
            fragment: percent_decode(fragment),
        };
    }
    if destination.starts_with("//") {
        return LinkTarget::External {
            url: destination.to_string(),
        };
    }
    if let Some(scheme) = scheme_of(destination) {
        let scheme = scheme.to_ascii_lowercase();
        return match scheme.as_str() {
            "http" | "https" | "mailto" => LinkTarget::External {
                url: destination.to_string(),
            },
            "file" => {
                let rest = &destination[scheme.len() + 1..];
                let rest = rest.strip_prefix("//").map_or(rest, |after_slashes| {
                    // `file://localhost/path` and `file:///path` both mean
                    // the local path `/path`.
                    after_slashes
                        .strip_prefix("localhost")
                        .filter(|path| path.starts_with('/'))
                        .unwrap_or(after_slashes)
                });
                file_target(rest)
            }
            _ => LinkTarget::Other {
                scheme,
                url: destination.to_string(),
            },
        };
    }
    file_target(destination)
}

fn file_target(destination: &str) -> LinkTarget {
    let (before_fragment, fragment) = match destination.split_once('#') {
        Some((before, fragment)) => (before, Some(percent_decode(fragment))),
        None => (destination, None),
    };
    let path = before_fragment
        .split_once('?')
        .map_or(before_fragment, |(path, _query)| path);
    LinkTarget::File {
        path: percent_decode(path),
        fragment,
    }
}

/// Returns the URI scheme of `destination`, if it has one.
///
/// A scheme is `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )` followed by `:`.
/// Single-letter schemes are rejected so that Windows paths such as
/// `C:\notes.md` are treated as file paths.
fn scheme_of(destination: &str) -> Option<&str> {
    let colon = destination.find(':')?;
    let scheme = &destination[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if scheme.len() < 2
        || !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    Some(scheme)
}

/// Decodes `%XX` escapes. Invalid escapes are kept verbatim and invalid UTF-8
/// in the decoded bytes is replaced with U+FFFD.
pub(crate) fn percent_decode(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let decoded = if bytes[index] == b'%' {
            match (
                bytes.get(index + 1).and_then(|b| hex_value(*b)),
                bytes.get(index + 2).and_then(|b| hex_value(*b)),
            ) {
                (Some(high), Some(low)) => Some(high * 16 + low),
                _ => None,
            }
        } else {
            None
        };
        match decoded {
            Some(byte) => {
                out.push(byte);
                index += 3;
            }
            None => {
                out.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_urls() {
        for url in [
            "http://example.com",
            "https://example.com/a?b#c",
            "HTTPS://EXAMPLE.COM",
            "mailto:someone@example.com",
            "//cdn.example.com/x.png",
        ] {
            assert_eq!(
                classify_link(url),
                LinkTarget::External {
                    url: url.to_string()
                },
                "{url}"
            );
        }
    }

    #[test]
    fn anchors() {
        assert_eq!(
            classify_link("#install"),
            LinkTarget::Anchor {
                fragment: "install".into()
            }
        );
        assert_eq!(
            classify_link("#caf%C3%A9"),
            LinkTarget::Anchor {
                fragment: "café".into()
            }
        );
        assert_eq!(
            classify_link("#"),
            LinkTarget::Anchor {
                fragment: String::new()
            }
        );
    }

    #[test]
    fn file_paths() {
        assert_eq!(
            classify_link("docs/guide.md"),
            LinkTarget::File {
                path: "docs/guide.md".into(),
                fragment: None
            }
        );
        assert_eq!(
            classify_link("../a%20b.md#part-2"),
            LinkTarget::File {
                path: "../a b.md".into(),
                fragment: Some("part-2".into())
            }
        );
        assert_eq!(
            classify_link("/abs/path.md?raw=1#x"),
            LinkTarget::File {
                path: "/abs/path.md".into(),
                fragment: Some("x".into())
            }
        );
        assert_eq!(
            classify_link("C:\\notes\\a.md"),
            LinkTarget::File {
                path: "C:\\notes\\a.md".into(),
                fragment: None
            }
        );
        assert_eq!(
            classify_link("file:///tmp/a%20b.md"),
            LinkTarget::File {
                path: "/tmp/a b.md".into(),
                fragment: None
            }
        );
        assert_eq!(
            classify_link("file://localhost/tmp/a.md#h"),
            LinkTarget::File {
                path: "/tmp/a.md".into(),
                fragment: Some("h".into())
            }
        );
    }

    #[test]
    fn other_schemes_and_empty() {
        assert_eq!(
            classify_link("javascript:alert(1)"),
            LinkTarget::Other {
                scheme: "javascript".into(),
                url: "javascript:alert(1)".into()
            }
        );
        assert_eq!(
            classify_link("TEL:+420123"),
            LinkTarget::Other {
                scheme: "tel".into(),
                url: "TEL:+420123".into()
            }
        );
        assert_eq!(classify_link(""), LinkTarget::Empty);
        assert_eq!(classify_link("   "), LinkTarget::Empty);
    }

    #[test]
    fn percent_decoding_is_lenient() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("%ff"), "\u{fffd}");
        assert_eq!(percent_decode("a%2Fb"), "a/b");
    }
}
