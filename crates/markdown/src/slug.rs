//! GitHub-style heading anchors.

use std::collections::HashMap;

use crate::model::{Block, BlockKind, plain_text};

/// Turns heading text into a GitHub-style anchor slug.
///
/// The text is lower-cased, letters, digits, `-` and `_` are kept, spaces
/// become `-` and everything else is removed. Uniqueness within a document is
/// handled by the parser (see [`crate::Heading::anchor`]), not here.
pub(crate) fn slugify(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// Fills in [`crate::Heading::anchor`] for every heading, in document order.
///
/// Follows GitHub's algorithm: the first heading with a given slug keeps it,
/// later ones get `-1`, `-2`, ... appended, skipping anchors already taken.
pub(crate) fn assign_anchors(blocks: &mut [Block]) {
    let mut taken = HashMap::new();
    assign(blocks, &mut taken);
}

fn assign(blocks: &mut [Block], taken: &mut HashMap<String, usize>) {
    // Recursion depth is bounded by the parser's nesting cap.
    for block in blocks {
        if let BlockKind::Heading(heading) = &mut block.kind {
            let base = match &heading.explicit_id {
                Some(id) => id.clone(),
                None => slugify(&plain_text(&heading.content)),
            };
            let mut anchor = base.clone();
            while taken.contains_key(&anchor) {
                let count = taken.entry(base.clone()).or_insert(0);
                *count += 1;
                anchor = format!("{base}-{count}");
            }
            taken.insert(anchor.clone(), 0);
            heading.anchor = anchor;
        }
        assign(block.children_mut(), taken);
    }
}

#[cfg(test)]
mod tests {
    use super::slugify;

    #[test]
    fn slugs_follow_github_rules() {
        assert_eq!(slugify("Hello World"), "hello-world");
        assert_eq!(slugify("  What's new in v1.2?  "), "whats-new-in-v12");
        assert_eq!(
            slugify("snake_case and kebab-case"),
            "snake_case-and-kebab-case"
        );
        assert_eq!(slugify("Příliš žluťoučký kůň"), "příliš-žluťoučký-kůň");
        assert_eq!(slugify("a  b"), "a--b");
        assert_eq!(slugify("!!!"), "");
        assert_eq!(slugify("日本語 タイトル"), "日本語-タイトル");
    }
}
