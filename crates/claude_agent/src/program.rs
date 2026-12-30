//! The two programs that have to be on the disk: the sidecar, which is inside this crate, and
//! Claude Code, which the user has installed.

use std::{
    ffi::OsStr,
    fs::{self, Permissions},
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use tempfile::NamedTempFile;

/// The compiled sidecar, packed by zstd.
const PACKED: &[u8] = include_bytes!(env!("CLAUDE_AGENT_PATH"));

/// The version of the sidecar inside, from `claude_agent/package.json`.
pub(crate) const VERSION: &str = env!("CLAUDE_AGENT_VERSION");

/// When it was built, in nanoseconds. The unpacked file has it as its time, so another build of the
/// same version is told from this one.
const BUILT: u64 = match u64::from_str_radix(env!("CLAUDE_AGENT_BUILT"), 10) {
    Ok(time) => time,
    Err(_) => panic!("the build script gives a number"),
};

const NAME: &str = "claude_agent";

const UNUSED_AFTER: Duration = Duration::from_hours(30 * 24);

/// Where the sidecar is: `~/.aigent/bin/claude_agent/<version>/claude_agent`. Unpacks it when this
/// version is not there yet.
pub(crate) fn sidecar() -> io::Result<PathBuf> {
    unpack(&paths::Directory::bin_directory()?.join(NAME))
}

fn unpack(versions: &Path) -> io::Result<PathBuf> {
    let folder = versions.join(VERSION);
    let program = folder.join(NAME);
    let built = UNIX_EPOCH + Duration::from_nanos(BUILT);
    let size = zstd::zstd_safe::get_frame_content_size(PACKED)
        .ok()
        .flatten();

    // A crash of the computer may leave a file that is not whole.
    if fs::metadata(&program).is_ok_and(|file| {
        Some(file.len()) == size && file.modified().is_ok_and(|time| time == built)
    }) {
        return Ok(program);
    }

    fs::create_dir_all(&folder)?;
    remove_unused(versions);

    // Renamed only when it is whole, so another process never starts a half of it.
    let mut file = NamedTempFile::with_prefix_in("new-", &folder)?;

    zstd::stream::copy_decode(PACKED, &mut file)?;
    file.as_file()
        .set_permissions(Permissions::from_mode(0o700))?;
    file.as_file().set_modified(built)?;
    file.persist(&program)?;

    Ok(program)
}

/// Other versions are left for the applications that use them. One that is still needed after this
/// time is just unpacked again, and a running program does not mind that its file is gone. The time
/// of a folder is that of the last unpacking in it.
fn remove_unused(versions: &Path) {
    for entry in fs::read_dir(versions).into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|folder| folder.modified())
            .map(|time| time.elapsed().unwrap_or_default());

        if entry.file_name() != VERSION
            && age.is_ok_and(|age| age > UNUSED_AFTER)
            && let Err(error) = fs::remove_dir_all(entry.path())
        {
            tracing::warn!(
                "an unused sidecar stays in {}: {error}",
                entry.path().display()
            );
        }
    }
}

/// Finds Claude Code in `PATH` and where its installers put it. An application started from the Dock
/// has only the `PATH` of the system.
pub(crate) fn claude_code() -> Option<PathBuf> {
    find(
        std::env::var_os("PATH").as_deref(),
        std::env::home_dir().as_deref(),
    )
}

fn find(path: Option<&OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let from_path = path.into_iter().flat_map(std::env::split_paths);
    let from_home = home.into_iter().flat_map(|home| {
        [".local/bin", ".claude/local", ".bun/bin"].map(|folder| home.join(folder))
    });
    let shared = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);

    from_path
        .chain(from_home)
        .chain(shared)
        .map(|folder| folder.join("claude"))
        .find(|program| {
            program.is_absolute()
                && fs::metadata(program).is_ok_and(|file| {
                    file.is_file() && file.permissions().mode() & 0o111 != 0
                })
        })
}

#[cfg(test)]
mod tests {
    use std::{
        fs::File, os::unix::fs::MetadataExt, process::Command, thread,
        time::SystemTime,
    };

    use tempfile::tempdir;

    use super::*;

    fn write_program(folder: &Path, mode: u32) -> PathBuf {
        let program = folder.join("claude");

        fs::create_dir_all(folder).unwrap();
        fs::write(&program, "").unwrap();
        fs::set_permissions(&program, Permissions::from_mode(mode)).unwrap();

        program
    }

    #[test]
    fn the_sidecar_is_unpacked_once_and_runs() {
        let folder = tempdir().unwrap();
        let versions = folder.path().join("deep/inside");
        let program = unpack(&versions).unwrap();
        let inode = || fs::metadata(&program).unwrap().ino();
        let first = inode();

        assert_eq!(program, versions.join(VERSION).join("claude_agent"));
        assert_eq!(unpack(&versions).unwrap(), program);
        assert_eq!(inode(), first);
        assert_eq!(fs::read_dir(versions.join(VERSION)).unwrap().count(), 1);
        // Without an input it ends at once.
        assert!(Command::new(&program).output().unwrap().status.success());
    }

    #[test]
    fn a_sidecar_that_is_not_whole_or_of_another_build_is_replaced() {
        let folder = tempdir().unwrap();
        let program = unpack(folder.path()).unwrap();
        let whole = fs::metadata(&program).unwrap();

        fs::write(&program, "half").unwrap();
        unpack(folder.path()).unwrap();
        assert_eq!(fs::metadata(&program).unwrap().len(), whole.len());

        // The same version and size, built at another time.
        let other = File::options().write(true).open(&program).unwrap();

        other.set_modified(SystemTime::now()).unwrap();
        unpack(folder.path()).unwrap();
        assert_eq!(
            fs::metadata(&program).unwrap().modified().unwrap(),
            whole.modified().unwrap()
        );
    }

    #[test]
    fn several_threads_may_unpack_at_once() {
        let folder = tempdir().unwrap();

        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| unpack(folder.path()).unwrap());
            }
        });

        assert_eq!(
            fs::read_dir(folder.path().join(VERSION)).unwrap().count(),
            1
        );
    }

    #[test]
    fn only_old_versions_are_removed() {
        let folder = tempdir().unwrap();
        let version = |name: &str, days: u32| {
            let path = folder.path().join(name);

            fs::create_dir(&path).unwrap();
            fs::write(path.join("claude_agent"), "").unwrap();
            File::open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_hours(24) * days)
                .unwrap();
            path
        };
        let old = version("0.0.1", 31);
        let recent = version("0.0.2", 29);
        let own = version(VERSION, 31);

        remove_unused(folder.path());

        assert!(!old.exists());
        assert!(recent.exists() && own.exists());
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_an_error() {
        assert!(unpack(Path::new("/dev/null/cache")).is_err());
    }

    #[test]
    fn claude_code_is_found_in_the_path_first() {
        let folder = tempdir().unwrap();
        let home = folder.path().join("home");
        let bin = folder.path().join("bin");
        let in_home = write_program(&home.join(".local/bin"), 0o755);
        let in_path = write_program(&bin, 0o755);

        assert_eq!(find(Some(bin.as_os_str()), Some(&home)), Some(in_path));
        assert_eq!(find(None, Some(&home)), Some(in_home));
    }

    /// The test runs itself again in an environment where only the `PATH` leads to Claude Code.
    #[test]
    fn claude_code_is_looked_for_in_the_environment() {
        const EXPECTED: &str = "EXPECTED_CLAUDE_CODE";

        if let Some(expected) = std::env::var_os(EXPECTED) {
            assert_eq!(claude_code(), Some(expected.into()));
            return;
        }

        let folder = tempdir().unwrap();
        let program = write_program(folder.path(), 0o755);
        let name = "program::tests::claude_code_is_looked_for_in_the_environment";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("PATH", folder.path())
            .env(EXPECTED, program)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);

        assert!(
            output.status.success() && said.contains("1 passed"),
            "{said}"
        );
    }

    #[test]
    fn what_cannot_run_is_not_claude_code() {
        let folder = tempdir().unwrap();
        let plain = folder.path().join("plain");
        let directory = folder.path().join("directory");
        let home = folder.path().join("home");
        let expected = write_program(&home.join(".local/bin"), 0o755);

        write_program(&plain, 0o644);
        fs::create_dir_all(directory.join("claude")).unwrap();

        let path = std::env::join_paths([Path::new("relative"), &plain, &directory])
            .unwrap();

        assert_eq!(find(Some(&path), Some(&home)), Some(expected));
    }
}
