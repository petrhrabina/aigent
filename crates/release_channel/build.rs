#![expect(
    clippy::disallowed_methods,
    reason = "a build script is no part of the application and has the environment of cargo"
)]

use std::{env, error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_DISTRIBUTION");
    println!("cargo:rerun-if-env-changed=RELEASE_TAG_NAME");

    let branch = branch();

    // For the build script of `meta`, which names the version after it.
    println!("cargo::metadata=branch={branch}");

    let file = Path::new(&env::var("OUT_DIR")?).join("release_channel.rs");

    #[rustfmt::skip]
    let channel = format!(r#"
        pub const NAME: &str = "Aigent-{branch}";
    "#);

    fs::write(file, channel)?;

    Ok(())
}

fn branch() -> &'static str {
    // For any downstream that complains about us doing magic
    if env::var("CARGO_FEATURE_DISTRIBUTION").is_ok() {
        return "Stable";
    }

    // Only a release build names a tag: without one it is a nightly or a debug build.
    let release_tag = env::var("RELEASE_TAG_NAME").unwrap_or_default();

    if release_tag.starts_with('v') {
        "Stable"
    } else {
        #[cfg(not(debug_assertions))]
        let release = "Nightly";
        #[cfg(debug_assertions)]
        let release = "Debug";

        release
    }
}
