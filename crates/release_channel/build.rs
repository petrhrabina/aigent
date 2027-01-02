//! Decides which kind of Aigent is built, for `src/release_channel.rs` and for the build script of
//! `meta`.

#![expect(
    clippy::disallowed_methods,
    reason = "a build script is no part of the application, `fs` is for the running one"
)]

use std::{env, error::Error, fs, path::PathBuf};

/// The tag of the release that is built, set by who releases.
const TAG: &str = "RELEASE_TAG_NAME";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed={TAG}");

    let channel = channel()?;
    println!("cargo::metadata=channel={channel}");

    let out = PathBuf::from(env::var("OUT_DIR")?).join("release_channel.rs");
    let code = format!(
        "/// The name of the application with its channel.\n\
         pub const NAME: &str = \"Aigent-{channel}\";\n"
    );
    fs::write(out, code)?;
    Ok(())
}

fn channel() -> Result<&'static str, Box<dyn Error>> {
    let is_tagged =
        env::var_os(TAG).is_some_and(|tag| tag.as_encoded_bytes().starts_with(b"v"));
    if cfg!(feature = "distribution") || is_tagged {
        return Ok("Stable");
    }
    // Cargo gives the root of a derived profile, so there are only these two.
    match env::var("PROFILE")?.as_str() {
        "debug" => Ok("Debug"),
        "release" => Ok("Nightly"),
        other => Err(format!("no channel belongs to the profile {other:?}").into()),
    }
}
