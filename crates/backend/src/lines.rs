//! Single lines of a file, for a list of places in many of them.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

/// Of a larger file no lines are read, as the search leaves it out too.
const LARGEST: u64 = 20 * 1024 * 1024;

/// The lines with these numbers, from one and without their ends. One past the end is empty.
pub(crate) fn read(path: &Path, numbers: &[usize]) -> io::Result<Vec<String>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path)?;
    file.take(LARGEST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LARGEST {
        return Ok(vec![String::new(); numbers.len()]);
    }
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<_> = text.lines().collect();
    let line = |number: &usize| {
        let line = number.checked_sub(1).and_then(|ix| all.get(ix));
        line.map(|line| line.to_string()).unwrap_or_default()
    };
    Ok(numbers.iter().map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_come_by_their_numbers() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::write(&path, "one\r\ntwo\nthree").unwrap();
        let lines = read(&path, &[3, 1, 1, 9, 0]).unwrap();
        assert_eq!(lines, ["three", "one", "one", "", ""]);
        read(&folder.path().join("gone"), &[1]).unwrap_err();
    }
}
