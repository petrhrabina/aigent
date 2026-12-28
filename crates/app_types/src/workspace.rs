use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LapceWorkspace {
    pub path: Option<PathBuf>,
    pub last_open: u64,
}

impl LapceWorkspace {
    pub fn display(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let name = path.file_name().unwrap_or(path.as_os_str());
        Some(name.to_string_lossy().to_string())
    }
}

/// The folder of a project written the one way its threads are found by, letter by letter:
/// without a slash at the end.
pub fn project_folder(path: &Path) -> PathBuf {
    path.components().collect()
}

/// What the agent's column shows once the project it is of is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShowThread {
    /// What it showed before.
    Last,
    New,
    /// The thread with this id.
    Stored(String),
}

/// The name of the folder that the state of the workspace is stored in. `Local` is from the time
/// there were remote workspaces, and keeps what was stored then.
impl std::fmt::Display for LapceWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Local:{}",
            self.path.as_ref().and_then(|p| p.to_str()).unwrap_or("")
        )
    }
}
