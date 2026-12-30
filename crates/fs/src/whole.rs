use std::io::{self, ErrorKind};
use std::path::Path;

/// The text of the file, `None` when there is no such file.
///
/// # Errors
///
/// Fails when it is there and cannot be read, or it is no text.
pub fn read_if_any(path: impl AsRef<Path>) -> io::Result<Option<String>> {
    match crate::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Puts a whole new file in the place of the old one, so that nobody reads a half of it. A link stays, its
/// target is written, and the permissions stay too. The file need not be there, its folder does.
///
/// # Errors
///
/// Fails when the folder cannot be written to. The old file is then as it was.
pub fn replace(path: impl AsRef<Path>, text: impl AsRef<[u8]>) -> io::Result<()> {
    let path = path.as_ref();
    let path = match crate::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == ErrorKind::NotFound => path.to_path_buf(),
        Err(error) => return Err(error),
    };
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.new", std::process::id()));
    let new = path.with_file_name(name);
    let written = crate::write(&new, text).and_then(|()| {
        match crate::metadata(&path) {
            Ok(old) => crate::set_permissions(&new, old.permissions())?,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        crate::rename(&new, &path)
    });
    if written.is_err()
        && let Err(error) = crate::remove_file(&new)
    {
        tracing::debug!(%error, "no half written file is left");
    }
    written
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_whole_file_takes_the_place_of_the_old_one_behind_its_link() {
        let folder = tempfile::tempdir().unwrap();
        let (path, link) = (folder.path().join("a"), folder.path().join("link"));
        assert_eq!(read_if_any(&path).unwrap(), None);
        replace(&path, "1").unwrap();
        crate::set_permissions(&path, crate::Permissions::from_mode(0o600)).unwrap();
        crate::symlink(&path, &link).unwrap();
        replace(&link, "2").unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(read_if_any(&path).unwrap().as_deref(), Some("2"));
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(crate::read_dir(folder.path()).unwrap().count(), 2);

        replace(folder.path().join("gone/a"), "1").unwrap_err();
    }

    #[test]
    fn an_error_names_the_file() {
        let error = crate::read_to_string("/no/such/file").unwrap_err();
        assert!(error.to_string().contains("/no/such/file"), "{error}");
    }
}
