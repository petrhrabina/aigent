//! Line framing shared by the stdout and stderr readers.

use std::io::{self, BufRead};

/// Result of reading one line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// The stream ended and there was no more data.
    Eof,
    /// A line (without its `\n`) is in the buffer.
    Complete,
    /// A line longer than the limit was skipped; the buffer is empty. The
    /// value is the length of the skipped line in bytes.
    Oversized(usize),
}

/// Reads bytes up to the next `\n` into `buf` (which is cleared first).
///
/// Unlike [`BufRead::read_until`] the memory used is bounded: once a line
/// exceeds `max` bytes its content is dropped and the rest is skipped without
/// being stored. A final line without `\n` is returned as a normal line.
pub(crate) fn read_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<Line> {
    buf.clear();
    let mut total = 0usize;
    let mut oversized = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            return Ok(if total == 0 {
                Line::Eof
            } else if oversized {
                Line::Oversized(total)
            } else {
                Line::Complete
            });
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        total += chunk.len();
        if !oversized {
            if buf.len() + chunk.len() > max {
                oversized = true;
                // Give the memory of the partial line back right away.
                *buf = Vec::new();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(if oversized {
                Line::Oversized(total)
            } else {
                Line::Complete
            });
        }
    }
}

/// Removes trailing `\r` and surrounding ASCII whitespace.
pub(crate) fn trim(line: &[u8]) -> &[u8] {
    line.trim_ascii()
}

/// A short, printable excerpt of a line for log messages.
pub(crate) fn preview(line: &[u8]) -> String {
    const LIMIT: usize = 200;
    let text = String::from_utf8_lossy(&line[..line.len().min(LIMIT)]);
    if line.len() > LIMIT {
        format!("{text}… ({} bytes)", line.len())
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;

    use super::*;

    fn lines(input: &[u8], max: usize, capacity: usize) -> Vec<(Line, Vec<u8>)> {
        let mut reader = BufReader::with_capacity(capacity, input);
        let mut buf = Vec::new();
        let mut out = Vec::new();
        loop {
            let line = read_line(&mut reader, &mut buf, max).unwrap();
            if line == Line::Eof {
                return out;
            }
            out.push((line, buf.clone()));
        }
    }

    #[test]
    fn splits_lines_across_small_buffers() {
        let got = lines(b"one\n\ntwo\r\nlast", 100, 2);
        assert_eq!(
            got,
            vec![
                (Line::Complete, b"one".to_vec()),
                (Line::Complete, b"".to_vec()),
                (Line::Complete, b"two\r".to_vec()),
                (Line::Complete, b"last".to_vec()),
            ]
        );
        assert_eq!(trim(b"two\r"), b"two");
        assert_eq!(trim(b" \t\r"), b"");
    }

    #[test]
    fn skips_oversized_lines_and_recovers() {
        let got = lines(b"0123456789abcdef\nok\n0123456789", 8, 3);
        assert_eq!(
            got,
            vec![
                (Line::Oversized(16), Vec::new()),
                (Line::Complete, b"ok".to_vec()),
                (Line::Oversized(10), Vec::new()),
            ]
        );
    }

    #[test]
    fn a_line_of_exactly_the_limit_is_kept() {
        let got = lines(b"12345678\n", 8, 64);
        assert_eq!(got, vec![(Line::Complete, b"12345678".to_vec())]);
    }

    #[test]
    fn preview_is_bounded_and_lossy() {
        assert_eq!(preview(b"abc"), "abc");
        assert!(preview(&[0xff, b'a']).ends_with('a'));
        let long = vec![b'x'; 1000];
        let text = preview(&long);
        assert!(text.len() < 300);
        assert!(text.contains("1000 bytes"));
    }
}
