use std::path::PathBuf;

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
