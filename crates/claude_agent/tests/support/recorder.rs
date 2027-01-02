//! The real Claude Code with a record of what it said. `task sidecar:claude:samples` makes samples of the records.

use std::{
    env,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Settings of the whole computer apply to every Claude Code, whatever its options say. Their hooks
/// and modes would change what the tests see, so the tests do not let it read them.
const WITHOUT_MANAGED_SETTINGS: &str = "(version 1)(allow default)(deny file-read* (subpath \"/Library/Application Support/ClaudeCode\"))";

/// Writes a program that runs Claude Code, and returns it with the file of the record. Given
/// variables replace all those that belong to Claude Code in the environment of this process.
pub fn recorder(
    folder: &Path,
    name: &str,
    variables: &[(&str, &str)],
) -> (PathBuf, PathBuf) {
    let program = folder.join("claude");
    let records =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude/var/live");
    let record = records.join(format!("{name}.jsonl"));
    let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let mut lines = vec!["#!/bin/bash".to_owned()];

    if !variables.is_empty() {
        // Only the values from this process, the SDK adds others under the same prefix. In a session of Claude Code
        // the variable of the checkpoints has the value that the SDK gives it too, so it would be lost.
        lines.extend(
            env::vars()
                .filter(|(name, _)| {
                    (name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE"))
                        && name != "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING"
                })
                .map(|(name, value)| {
                    format!("[ \"${name}\" = {} ] && unset {name}", quote(&value))
                }),
        );
    }

    lines.extend(
        variables
            .iter()
            .map(|(name, value)| format!("export {name}={}", quote(value))),
    );
    lines.push(format!(
        "exec sandbox-exec -p {} {} \"$@\" > >(tee -a {})\n",
        quote(WITHOUT_MANAGED_SETTINGS),
        quote(claude_code().to_str().unwrap()),
        quote(record.to_str().unwrap())
    ));

    fs::create_dir_all(&records).unwrap();
    if let Err(error) = fs::remove_file(&record) {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
    }
    fs::write(&program, lines.join("\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

    (program, record)
}

fn claude_code() -> PathBuf {
    let home = env::home_dir().unwrap().join(".local/bin");
    let path = env::var_os("PATH").unwrap();

    env::split_paths(&path)
        .chain([home])
        .map(|folder| folder.join("claude"))
        .find(|program| program.is_file())
        .expect("Claude Code has to be installed")
}
