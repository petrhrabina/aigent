//! `StandInClaude` of `claude_agent/src/testing.ts` in the place of Claude Code: what it does is said by the
//! first word of a message. It stores nothing.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use backend::ClaudeSettings;

const STAND_IN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../claude_agent/src/testing.ts"
);

/// The program and the record of its starts.
pub struct StandIn {
    folder: PathBuf,
}

impl StandIn {
    /// Writes the program to the folder.
    pub fn new(folder: PathBuf) -> Self {
        fs::create_dir_all(&folder).unwrap();
        let this = Self { folder };
        let lines = [
            "#!/bin/sh".to_string(),
            format!("echo $$ >> '{}'", this.record().display()),
            format!("exec bun '{STAND_IN}' \"$@\"\n"),
        ];
        fs::write(this.program(), lines.join("\n")).unwrap();
        fs::set_permissions(this.program(), fs::Permissions::from_mode(0o755))
            .unwrap();
        this
    }

    fn program(&self) -> PathBuf {
        self.folder.join("claude")
    }

    fn record(&self) -> PathBuf {
        self.folder.join("starts")
    }

    /// With the conversations in the folder `config`, never those of the person.
    pub fn settings(&self, config: &Path) -> ClaudeSettings {
        ClaudeSettings {
            program: Some(self.program()),
            env: vec![("CLAUDE_CONFIG_DIR".into(), config.into())],
            ..ClaudeSettings::default()
        }
    }

    #[allow(dead_code, reason = "the preview of the window does without")]
    /// The processes that were started, the last one is the last.
    pub fn starts(&self) -> Vec<u32> {
        match fs::read_to_string(self.record()) {
            Ok(record) => record.lines().map(|it| it.parse().unwrap()).collect(),
            // It was not started yet.
            Err(_) => Vec::new(),
        }
    }
}
