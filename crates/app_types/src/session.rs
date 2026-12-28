//! What is stored of a window tab between sessions: its splits, its editor tabs and their
//! editors. The code that makes the live data from them is where that data is defined.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
};

use rpc::{disk::DiskStamp, plugin::VoltID};
use serde::{Deserialize, Serialize};

use crate::{
    debug::LapceBreakpoint, doc::DocContent,
    markdown_preview::MarkdownPreviewSource, panel::PanelInfo,
    split::SplitDirection,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct SplitInfo {
    pub children: Vec<SplitContentInfo>,
    pub direction: SplitDirection,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum SplitContentInfo {
    EditorTab(EditorTabInfo),
    Split(SplitInfo),
}

#[derive(Clone, Serialize, Deserialize)]
pub enum EditorTabChildInfo {
    Editor(EditorInfo),
    DiffEditor(DiffEditorInfo),
    Settings,
    ThemeColorSettings,
    Keymap,
    Volt(VoltID),
    /// The preview of a Markdown document. Sessions stored before it existed have none.
    MarkdownPreview(MarkdownPreviewSource),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EditorTabInfo {
    pub active: usize,
    pub is_focus: bool,
    pub children: Vec<EditorTabChildInfo>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EditorInfo {
    pub content: DocContent,
    pub unsaved: Option<String>,
    /// Whether the file had been on disk when the session was stored.
    #[serde(default)]
    pub was_on_disk: bool,
    /// What was on disk when the unsaved text was read from it or last saved.
    #[serde(default)]
    pub text_from: Option<DiskStamp>,
    pub offset: usize,
    pub scroll_offset: (f64, f64),
    pub confirmed: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DiffEditorInfo {
    pub left_content: DocContent,
    pub right_content: DocContent,
}

/// What is stored of the threads of the Agent panel, for all projects together: the bridge has
/// the threads, but not what the user did with them here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentThreads {
    /// The thread that was shown last, by the folder of its project.
    pub last: HashMap<PathBuf, LastThread>,
    /// The ids of those that ended a turn the user has not seen.
    pub unread: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LastThread {
    pub id: String,
    pub title: String,
}

/// What changes in [`AgentThreads`]. More windows change them, each says only what it did.
#[derive(Clone, Debug)]
pub enum AgentThreadsChange {
    /// The thread shown last in the project at `cwd`, or that there is none.
    Last {
        cwd: PathBuf,
        thread: Option<LastThread>,
    },
    Unread {
        id: String,
        unread: bool,
    },
}

/// What the Agent panel keeps for all workspaces.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentInfo {
    /// The account of new conversations.
    pub profile: Option<String>,
}

/// What is stored of the Projects panel, for all windows together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectsInfo {
    /// In the order the user gave them.
    pub projects: Vec<ProjectInfo>,
    /// Whether the section is unfolded.
    pub open: bool,
    /// The height the user gave it. Without one it is as high as what it shows.
    pub height: Option<f64>,
}

impl Default for ProjectsInfo {
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            open: true,
            height: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub path: PathBuf,
    /// Whether its threads are hidden.
    #[serde(default)]
    pub folded: bool,
}

/// What was written in a conversation with the agent and was not sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentDraft {
    pub text: String,
    /// The messages that waited for the end of a turn.
    pub queue: Vec<String>,
}

/// The drafts of a workspace by the ids of the conversations; a new one has an empty id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentDrafts {
    pub threads: BTreeMap<String, AgentDraft>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub split: SplitInfo,
    pub panel: PanelInfo,
    pub breakpoints: HashMap<PathBuf, Vec<LapceBreakpoint>>,
}
