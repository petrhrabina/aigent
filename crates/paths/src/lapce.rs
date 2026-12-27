//! What Lapce, which Aigent comes from, left on this computer.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::Directory;

/// Not copied: what is made again, and the socket of a Lapce that runs.
const LEFT: [&str; 5] = ["cache", "logs", "proxy", "updates", "local.sock"];

/// A folder of Lapce's that Aigent has copied: from where, and where to.
pub type Copied = (PathBuf, PathBuf);

impl Directory {
    /// Copies Lapce's settings, plugins, themes and sessions, if it has any, on the first start
    /// of Aigent: while there is no folder of Aigent's own. Lapce's stay as they are. Call it
    /// before any directory is read, which makes the folder.
    pub fn copy_from_lapce() -> io::Result<Vec<Copied>> {
        if Self::profile_dir().is_some() {
            return Ok(Vec::new());
        }
        let (Some(old), Some(new)) = (Self::lapce_dirs(), Self::project_dirs())
        else {
            return Ok(Vec::new());
        };
        let data = (old.data_local_dir(), new.data_local_dir());
        let config = (old.config_dir(), new.config_dir());
        let mut folders = vec![data];
        // On macOS they are one.
        if config != data {
            folders.push(config);
        }
        let mut copied = Vec::new();
        for (from, to) in folders {
            if copy_once(from, to)? {
                copied.push((from.to_path_buf(), to.to_path_buf()));
            }
        }
        Ok(copied)
    }
}

/// Copies the folder `from` to `to`, unless that is there or `from` is not. Whether it has.
fn copy_once(from: &Path, to: &Path) -> io::Result<bool> {
    if to.exists() || !from.is_dir() {
        return Ok(false);
    }
    let parent = to.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    // Under another name until all is there: a copy that broke off is not taken for a whole one.
    let mut name = to
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_os_string();
    name.push(format!(".copying-{}", std::process::id()));
    let part = parent.join(name);
    let done = copy_folder(from, &part, &LEFT).and_then(|()| fs::rename(&part, to));
    if let Err(err) = done {
        if let Err(left) = fs::remove_dir_all(&part) {
            tracing::warn!("a part of a copy is left in {part:?}: {left}");
        }
        return Err(err);
    }
    Ok(true)
}

fn copy_folder(from: &Path, to: &Path, left: &[&str]) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in from.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        if left.iter().any(|left| name == *left) {
            continue;
        }
        let (kind, to) = (entry.file_type()?, to.join(&name));
        if kind.is_symlink() {
            // A plugin that is being developed is a link to its folder.
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, to)?;
        } else if kind.is_dir() {
            copy_folder(&entry.path(), &to, &[])?;
        } else if kind.is_file() {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn the_first_start_copies_what_lapce_has_and_leaves_it_there() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (
            folder.path().join("Lapce"),
            folder.path().join("new/Aigent"),
        );
        write(old.join("settings.toml"), "[core]\n");
        write(old.join("plugins/a/logs/volt.toml"), "name = 'a'\n");
        write(old.join("logs/lapce.log"), "a line\n");
        std::os::unix::fs::symlink("/a/plugin", old.join("plugins/linked")).unwrap();
        let _socket =
            std::os::unix::net::UnixListener::bind(old.join("other.sock")).unwrap();

        assert!(copy_once(&old, &new).unwrap());
        assert_eq!(
            fs::read_to_string(new.join("settings.toml")).unwrap(),
            "[core]\n"
        );
        assert!(new.join("plugins/a/logs/volt.toml").is_file());
        assert_eq!(
            fs::read_link(new.join("plugins/linked")).unwrap(),
            Path::new("/a/plugin")
        );
        assert!(!new.join("logs").exists() && !new.join("other.sock").exists());
        assert!(old.join("logs/lapce.log").is_file());
        assert_eq!(new.parent().unwrap().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn what_aigent_has_is_never_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("Lapce"), folder.path().join("Aigent"));
        write(old.join("settings.toml"), "old");
        write(new.join("settings.toml"), "new");
        assert!(!copy_once(&old, &new).unwrap());
        assert_eq!(
            fs::read_to_string(new.join("settings.toml")).unwrap(),
            "new"
        );
        assert!(
            !copy_once(&folder.path().join("none"), &folder.path().join("b"))
                .unwrap()
        );
        assert!(!folder.path().join("b").exists());
    }

    #[test]
    fn a_copy_that_breaks_off_leaves_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("Lapce"), folder.path().join("Aigent"));
        write(old.join("a/closed"), "text");
        let closed = old.join("a/closed");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&closed).is_ok() {
            return; // Root reads everything.
        }
        assert!(copy_once(&old, &new).is_err());
        assert_eq!(folder.path().read_dir().unwrap().count(), 1);
    }
}
