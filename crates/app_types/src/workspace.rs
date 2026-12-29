use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LapceWorkspace {
    pub path: Option<PathBuf>,
}

impl LapceWorkspace {
    /// The name of the folder, or `None` when none is open.
    pub fn display(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let name = path.file_name().unwrap_or(path.as_os_str());
        Some(name.to_string_lossy().to_string())
    }
}
