//! Places in a patch: which line of the new file is at a line of the old one, and where a line is
//! after the patch has changed. No window.

/// The line of the new file that is at the place of `line` of the old one, both from one. `section` is
/// the patch of the file.
pub(crate) fn line_in_new(section: &str, line: usize) -> Option<usize> {
    let (mut old, mut new) = (0, 0);
    let mut last = None;
    for text in section.lines() {
        if let Some((start_old, start_new)) = starts_of(text) {
            (old, new) = (start_old, start_new);
            continue;
        }
        // The header of the file.
        if old == 0 && new == 0 {
            continue;
        }
        match text.as_bytes().first() {
            Some(b'-') => {
                if old == line {
                    // What is there now, or the end of the file.
                    return Some(new.max(1));
                }
                old += 1;
            }
            Some(b'+') => new += 1,
            Some(b'\\') => {}
            // Some programs leave out the space of an empty line.
            _ => {
                if old == line {
                    return Some(new);
                }
                (old, new) = (old + 1, new + 1);
            }
        }
        last = Some(new);
    }
    last
}

/// The numbers of the first lines by the header of a hunk, `@@ -1,5 +1,4 @@`.
fn starts_of(text: &str) -> Option<(usize, usize)> {
    let ranges = text.strip_prefix("@@ -")?;
    let (old, rest) = ranges.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let start = |range: &str| range.split(',').next()?.parse().ok();
    Some((start(old)?, start(new)?))
}

/// The patches of the single files in `text`.
pub(crate) fn sections(text: &str) -> impl Iterator<Item = &str> {
    const START: &str = "diff --git ";
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        // In a hunk every line has a sign before it.
        let end = rest[1..].find(&format!("\n{START}"));
        let end = end.map_or(rest.len(), |end| end + 2);
        let (section, after) = rest.split_at(end);
        rest = after;
        Some(section)
    })
}

/// Where the line `at` of `old` is in `new`, by what is the same before and after what has changed.
/// The lines are pairs of a number and a text. An empty `new` has no place.
pub(crate) fn moved_line<T: PartialEq>(
    old: &[(usize, T)],
    new: &[(usize, T)],
    at: usize,
) -> Option<usize> {
    let index = old.iter().position(|(number, _)| *number >= at)?;
    let same = |(a, b): &(&(usize, T), &(usize, T))| a.1 == b.1;
    let before = old.iter().zip(new).take_while(same).count();
    if index < before {
        return Some(new[index].0);
    }
    let left = old.len().min(new.len()) - before;
    let backwards = old.iter().rev().zip(new.iter().rev());
    let after = backwards.take(left).take_while(same).count();
    let from_end = old.len() - index;
    let index = match from_end <= after {
        true => new.len() - from_end,
        // In the middle of what has changed.
        false => index.min(new.len().checked_sub(1)?),
    };
    Some(new[index].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,5 +1,5 @@\n one\n-two\n-three\n+2\n+3\n+4\n four\n-five\n\\ No newline at end of file\n";

    #[test]
    fn a_line_of_the_old_file_has_its_place_in_the_new_one() {
        let new = |line| line_in_new(PATCH, line).unwrap();
        assert_eq!([1, 2, 3, 4, 5].map(new), [1, 2, 2, 5, 6]);
        // Further than the patch goes.
        assert_eq!(new(9), 6);
        assert_eq!(line_in_new("diff --git a/a b/a\nBinary files\n", 1), None);
    }

    #[test]
    fn a_patch_is_cut_to_its_files() {
        let two = format!("{PATCH}{PATCH}");
        assert_eq!(sections(&two).collect::<Vec<_>>(), [PATCH, PATCH]);
        assert_eq!(sections("").count(), 0);
    }

    #[test]
    fn a_line_is_found_after_what_was_written_before_it() {
        let lines = |text: &'static str| -> Vec<(usize, &str)> {
            text.split(' ')
                .enumerate()
                .map(|(i, it)| (i + 1, it))
                .collect()
        };
        let old = lines("a b c d e f");
        let moved = |new: &'static str, at| moved_line(&old, &lines(new), at);
        assert_eq!(moved("x y a b c d e f", 4), Some(6), "written above");
        assert_eq!(moved("a b c d e f x", 4), Some(4), "written below");
        assert_eq!(moved("a d e f", 5), Some(3), "removed above");
        assert_eq!(moved("a b x y z e f", 3), Some(3), "in the middle of it");
        assert_eq!(moved("a", 5), Some(1));
        assert_eq!(moved("a b c d e f", 9), None);
    }
}
