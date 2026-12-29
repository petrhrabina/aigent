//! Hands the compiled sidecar over to `src/program.rs`. `task sidecar:build` in the root of Aigent
//! makes it.

use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    time::SystemTime,
};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let packed = root.join("dist/sidecar.zst");
    let sources = root.join("src");

    println!("cargo::rerun-if-changed={}", packed.display());
    println!("cargo::rerun-if-changed={}", sources.display());

    let target = (
        env::var("CARGO_CFG_TARGET_OS").unwrap_or_default(),
        env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default(),
    );

    if (target.0.as_str(), target.1.as_str()) != ("macos", "aarch64") {
        println!("cargo::error=claude-agent runs only on macOS with Apple silicon");
        return;
    }

    let Ok(bytes) = fs::read(&packed) else {
        println!(
            "cargo::error={} is missing, run `task sidecar:build` in the root of Aigent (it needs Bun, https://bun.sh)",
            packed.display()
        );
        return;
    };

    if modified(&packed) < newest(&sources) {
        println!(
            "cargo::warning=The sidecar is older than its sources, run `task sidecar:build` in the root of Aigent"
        );
    }

    let mut hasher = DefaultHasher::new();

    bytes.hash(&mut hasher);
    println!("cargo::rustc-env=SIDECAR_PATH={}", packed.display());
    println!("cargo::rustc-env=SIDECAR_HASH={:016x}", hasher.finish());
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn newest(folder: &Path) -> Option<SystemTime> {
    let entries = fs::read_dir(folder).ok()?;

    entries
        .flatten()
        .filter_map(|entry| modified(&entry.path()))
        .max()
}
