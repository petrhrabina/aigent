//! Reads files so that another program's write to one can be told.

use std::{
    ffi::OsString,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use fs::{File, Metadata, OpenOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Above this a file's time and length stand in for its bytes, so that a save does not read it.
const LARGE: u64 = 16 * 1024 * 1024;

/// Tells one state of a file from another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiskStamp {
    NoFile,
    /// The SHA-256 of the file's bytes, in lower case hexadecimal.
    Bytes(String),
    /// Of a file that is too large to be read at each save.
    Large {
        len: u64,
        /// Seconds and nanoseconds since 1970.
        modified: Option<(u64, u32)>,
    },
}

/// What a save can write over, beside what its text comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overwrite {
    Anything,
    Nothing,
    Only(DiskStamp),
}

pub struct OnDisk {
    pub bytes: Vec<u8>,
    pub stamp: DiskStamp,
    pub mod_time: Option<SystemTime>,
}

/// Reads the file at `path`. Its time and length are those from before the read, so a write in
/// between is not taken for known.
///
/// # Errors
///
/// Fails when there is no such file or it cannot be read.
pub fn read(path: &Path) -> io::Result<OnDisk> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let stamp = match stamp_of_large(&metadata) {
        Some(stamp) => stamp,
        None => stamp_of_bytes([bytes.as_slice()]),
    };
    Ok(OnDisk {
        bytes,
        stamp,
        // Not every platform knows when a file was written.
        mod_time: metadata.modified().ok(),
    })
}

/// What is at `path` now.
///
/// # Errors
///
/// Fails when the file is there and cannot be read. One that is not there is [`DiskStamp::NoFile`].
pub fn stamp(path: &Path) -> io::Result<DiskStamp> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(DiskStamp::NoFile);
        }
        Err(err) => return Err(err),
    };
    if let Some(stamp) = stamp_of_large(&file.metadata()?) {
        return Ok(stamp);
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(DiskStamp::Bytes(format!("{:x}", hash.finalize())))
}

pub(crate) fn stamp_of_large(metadata: &Metadata) -> Option<DiskStamp> {
    let since_1970 = |time: SystemTime| {
        let since = time.duration_since(UNIX_EPOCH).ok()?;
        Some((since.as_secs(), since.subsec_nanos()))
    };
    (metadata.len() > LARGE).then(|| DiskStamp::Large {
        len: metadata.len(),
        modified: metadata.modified().ok().and_then(since_1970),
    })
}

pub(crate) fn stamp_of_bytes<'a>(
    parts: impl IntoIterator<Item = &'a [u8]>,
) -> DiskStamp {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    DiskStamp::Bytes(format!("{:x}", hash.finalize()))
}

const COPY: &str = ".aigent-copy";
/// What Lapce calls them: one it left behind is still a copy.
const LAPCE_COPY: &str = ".lapce-copy";

/// Whether the name is one that [`KeptCopy::of`] gives.
#[must_use]
pub fn is_copy(path: &Path) -> bool {
    path.file_name()
        .map(|name| name.to_string_lossy())
        .is_some_and(|name| name.contains(COPY) || name.contains(LAPCE_COPY))
}

/// What a file held before a save, in a file of Lapce's own beside it.
#[derive(Clone, Debug)]
pub struct KeptCopy {
    pub path: PathBuf,
    holds: DiskStamp,
}

impl KeptCopy {
    /// Copies the file to a new one beside it.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read or its folder cannot be written to. No copy is left then.
    pub fn of(path: &Path) -> io::Result<KeptCopy> {
        let mut from = File::open(path)?;
        let (path, mut to) = create_beside(path)?;
        let copied = io::copy(&mut from, &mut to);
        drop(to);
        match copied.and_then(|_| stamp(&path)) {
            Ok(holds) => Ok(KeptCopy { path, holds }),
            Err(err) => {
                remove(&path);
                Err(err)
            }
        }
    }

    /// Removes the copy, but not what another program has made of it.
    pub fn remove(self) {
        match stamp(&self.path) {
            Ok(holds) if holds == self.holds => remove(&self.path),
            Ok(_) => {}
            Err(err) => tracing::warn!(
                "the copy {:?} stays, it could not be read: {err:#}",
                self.path
            ),
        }
    }
}

fn remove(path: &Path) {
    if let Err(err) = fs::remove_file(path) {
        tracing::error!("{path:?} stays: {err:?}");
    }
}

/// Makes a file under a name that none has. Only its owner can read it, as the one it is a copy of
/// can be secret.
fn create_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut start = path.file_name().unwrap_or_default().to_os_string();
    let mut number = 1;
    loop {
        let mut name = start.clone();
        name.push(COPY);
        if number > 1 {
            name.push(number.to_string());
        }
        let copy = path.with_file_name(name);
        match options.open(&copy) {
            Ok(file) => return Ok((copy, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => number += 1,
            // The file's own name can be as long as a name can be.
            Err(err)
                if err.kind() == ErrorKind::InvalidFilename && !start.is_empty() =>
            {
                start = OsString::new();
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DiskStamp, KeptCopy, LARGE, read, stamp};

    #[test]
    fn the_stamp_of_a_known_text() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        fs::write(&path, "alpha\n").unwrap();
        let known = r#"{"bytes":"b6a98d9ce9a2d9149288fa3df42d377c3e42737afdcdaf714e33c0a100b51060"}"#;
        assert_eq!(
            serde_json::to_string(&stamp(&path).unwrap()).unwrap(),
            known
        );
        assert_eq!(read(&path).unwrap().stamp, stamp(&path).unwrap());
        let gone = stamp(&folder.path().join("b.txt")).unwrap();
        assert_eq!(serde_json::to_string(&gone).unwrap(), r#""no_file""#);
    }

    #[test]
    fn a_large_file_is_told_by_its_time_and_length() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let file = fs::File::create(&path).unwrap();
        file.set_len(LARGE).unwrap();
        assert!(matches!(stamp(&path).unwrap(), DiskStamp::Bytes(_)));
        file.set_len(LARGE + 1).unwrap();
        let before = stamp(&path).unwrap();
        assert!(matches!(before, DiskStamp::Large { len, .. } if len == LARGE + 1));
        assert_eq!(read(&path).unwrap().stamp, before);
        file.set_len(LARGE + 2).unwrap();
        assert_ne!(stamp(&path).unwrap(), before);
    }

    /// A folder can be opened and not read, as a file on a failing disk.
    #[test]
    fn a_copy_that_fails_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        fs::create_dir(&path).unwrap();
        assert!(KeptCopy::of(&path).is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
