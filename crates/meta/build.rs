//! Puts together the version and the target of this build for `src/meta.rs`. The version tells from
//! which commit a build is, when somebody reports a problem of one that was never released.

#![expect(
    clippy::disallowed_methods,
    reason = "a build script is no part of the application and has the environment of cargo"
)]

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() -> Result<(), String> {
    println!("cargo::rerun-if-changed=build.rs");

    let target = given("TARGET")?;
    let channel = given("DEP_RELEASE_CHANNEL_CHANNEL")?;
    let mut version = given("CARGO_PKG_VERSION")?;
    if channel != "Stable" {
        let commit = commit().unwrap_or_else(|why| {
            println!("cargo::warning=the version does not name the commit: {why}");
            "unknown".to_owned()
        });
        version = format!("{version}+{channel}.{commit}");
    }

    let out = PathBuf::from(given("OUT_DIR")?).join("meta.rs");
    let code = format!(
        "/// The version, with the channel and the commit unless it is a stable one.\n\
         pub const VERSION: &str = {version:?};\n\
         /// The platform that this build is for.\n\
         pub const TARGET: &str = {target:?};\n"
    );
    fs::write(&out, code).map_err(|err| format!("{}: {err}", out.display()))
}

/// A variable that cargo promises to a build script.
fn given(name: &str) -> Result<String, String> {
    env::var(name).map_err(|err| format!("{name}: {err}"))
}

/// The short hash of the current commit. Has this script run again once `HEAD` is on another branch.
fn commit() -> Result<String, String> {
    // In a worktree it is not in the `.git` of the checkout, so git is asked where it is.
    let head = git(&["--path-format=absolute", "--git-path", "HEAD"])?;
    // Cargo takes a file that is not there for changed, with every build.
    if Path::new(&head).exists() {
        println!("cargo::rerun-if-changed={head}");
    }
    git(&["--short", "HEAD"])
}

/// What `git rev-parse` says to the question. The error is one line, as a warning of cargo has to be.
fn git(question: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("rev-parse")
        .args(question)
        .output()
        .map_err(|err| format!("git cannot be run: {err}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        return Err(format!("git has failed, {}: {said}", output.status));
    }
    let answer = String::from_utf8(output.stdout)
        .map_err(|err| format!("the answer of git is not a text: {err}"))?;
    Ok(answer.trim_end().to_owned())
}
