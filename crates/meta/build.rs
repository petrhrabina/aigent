use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::Result;

#[derive(Debug)]
struct ReleaseInfo {
    version: String,
    // Read by the line printed during compilation only.
    #[allow(dead_code)]
    branch: String,
}

/// What the build script of `release_channel` hands over through its `links` key.
const RELEASE_CHANNEL_BRANCH: &str = "DEP_RELEASE_CHANNEL_BRANCH";

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    // The version below names the commit, so run again when HEAD moves. A path that does not
    // exist would make cargo run this script on every build, so name the file only when found.
    if let Some(head) = git_head_file() {
        println!("cargo:rerun-if-changed={}", head.display());
    }
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    println!("cargo:rerun-if-env-changed={RELEASE_CHANNEL_BRANCH}");

    let release_info = get_info()?;

    // Print info to terminal during compilation
    println!("cargo::warning=Compiling meta: {release_info:?}");

    let meta_file = Path::new(&env::var("OUT_DIR")?).join("meta.rs");

    let ReleaseInfo { version, .. } = release_info;
    let target = env::var("TARGET")?;

    #[rustfmt::skip]
    let meta = format!(r#"
        pub const VERSION: &str = "{version}";
        pub const TARGET: &str = "{target}";
    "#);

    fs::write(meta_file, meta)?;

    Ok(())
}

/// The `HEAD` file of the checkout this crate is built in: `.git/HEAD` of the nearest directory
/// above that has a `.git`, or, where `.git` is a file (a worktree or a submodule), `HEAD` in
/// the git directory that file points to.
fn git_head_file() -> Option<PathBuf> {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR")?);
    let (dir, dot_git) = manifest_dir
        .ancestors()
        .map(|dir| (dir, dir.join(".git")))
        .find(|(_, dot_git)| dot_git.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let contents = match fs::read_to_string(&dot_git) {
            Ok(contents) => contents,
            Err(err) => {
                println!(
                    "cargo::warning=Failed to read {}, a new commit does not \
                     rebuild meta: {err}",
                    dot_git.display()
                );
                return None;
            }
        };
        let pointed = contents.lines().next()?.strip_prefix("gitdir:")?.trim();
        // A relative path is relative to the directory holding the `.git` file.
        dir.join(pointed)
    };
    let head = git_dir.join("HEAD");
    head.is_file().then_some(head)
}

fn get_info() -> Result<ReleaseInfo> {
    // CARGO_PKG_* are always available, even in build scripts
    let cargo_tag = env!("CARGO_PKG_VERSION");

    // Debug, Nightly or Stable, as the build script of `release_channel` decided.
    let branch = env::var(RELEASE_CHANNEL_BRANCH)?;

    let release_info = if branch == "Stable" {
        ReleaseInfo {
            version: cargo_tag.to_string(),
            branch,
        }
    } else {
        let tag = format!(
            "{cargo_tag}+{branch}.{}",
            get_head().unwrap_or("unknown".to_string())
        );
        ReleaseInfo {
            version: tag,
            branch,
        }
    };

    Ok(release_info)
}

#[cfg(not(target_os = "linux"))]
fn get_head() -> Option<String> {
    let repo = match git2::Repository::discover(format!(
        "{}/..",
        // Cargo sets it for every build script.
        env::var("CARGO_MANIFEST_DIR").ok()?
    )) {
        Ok(v) => v,
        Err(err) => {
            println!("cargo::warning=Failed to obtain git repo: {err}");
            return None;
        }
    };
    let reference = match repo.head() {
        Ok(v) => v,
        Err(err) => {
            println!("cargo::warning=Failed to obtain head: {err}");
            return None;
        }
    };
    let commit = reference.target();
    println!("cargo::warning=Commit found: {commit:?}");
    commit.map(|s| s.to_string().split_at(7).0.to_owned())
}

#[cfg(target_os = "linux")]
fn get_head() -> Option<String> {
    let cmd = match std::process::Command::new("git")
        .args(["show", "--pretty=format:%h", "--no-patch"])
        .output()
    {
        Ok(cmd) => cmd,
        Err(err) => {
            println!("cargo::warning=Failed to run git for the commit: {err}");
            return None;
        }
    };
    if !cmd.status.success() {
        println!(
            "cargo::warning=git did not tell the commit ({}): {}",
            cmd.status,
            String::from_utf8_lossy(&cmd.stderr).trim()
        );
    }

    let commit = String::from_utf8_lossy(&cmd.stdout);
    let commit = commit.trim();

    Some(commit.to_string())
}
