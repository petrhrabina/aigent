//! Hands the compiled program in TypeScript over to `src/program.rs`. `task sidecar:claude:build` makes
//! it, from the folder `sidecar/claude` in the root of the repository.

#![expect(
    clippy::disallowed_methods,
    reason = "a build script is no part of the application and has the environment of cargo"
)]

#[path = "build/sources.rs"]
mod sources;

use std::{
    env,
    error::Error,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

fn main() -> Result<(), Box<dyn Error>> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude");
    let packed = project.join("dist/claude_agent.zst");

    println!("cargo::rerun-if-changed=build");
    println!("cargo::rerun-if-changed={}", packed.display());
    println!(
        "cargo::rerun-if-changed={}",
        project.join(sources::SUMS).display()
    );
    println!("cargo::rerun-if-changed={}", project.join("src").display());

    for file in sources::files(&project)? {
        println!("cargo::rerun-if-changed={}", project.join(file).display());
    }

    let target = (
        env::var("CARGO_CFG_TARGET_OS")?,
        env::var("CARGO_CFG_TARGET_ARCH")?,
    );

    // The tests on GitHub run on Linux.
    if !matches!(
        (target.0.as_str(), target.1.as_str()),
        ("macos", "aarch64") | ("linux", _)
    ) {
        println!("cargo::error=claude_agent runs only on macOS with Apple silicon");
        return Ok(());
    }

    if let Some(difference) = sources::difference(&project)? {
        println!(
            "cargo::error=The program in sidecar/claude/dist is not of these sources: {difference}. Run `task sidecar:claude:build` in the root of Aigent (it needs Bun, https://bun.sh)"
        );
        return Ok(());
    }

    let manifest: Value =
        serde_json::from_slice(&fs::read(project.join("package.json"))?)?;
    let version = manifest["version"]
        .as_str()
        .ok_or("sidecar/claude/package.json has no version")?;

    println!("cargo::rustc-env=CLAUDE_AGENT_VERSION={version}");
    println!("cargo::rustc-env=CLAUDE_AGENT_PATH={}", packed.display());
    println!(
        "cargo::rustc-env=CLAUDE_AGENT_BUILT={}",
        nanoseconds(fs::metadata(&packed)?.modified()?)?
    );

    Ok(())
}

fn nanoseconds(time: SystemTime) -> Result<u128, Box<dyn Error>> {
    Ok(time.duration_since(UNIX_EPOCH)?.as_nanos())
}
