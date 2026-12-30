//! The data of the application and questions about them.

use document::FileId;
use std::collections::HashMap;
use std::path::PathBuf;

use git::Change;
use lsp::Utf16Position;
use page::Scope;
use project::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thread::{Thread, ThreadId};
use transcript::FileEdit;
use workflow::{BusyRun, WorkflowId};
use workspace::{Workspace, WorkspaceId};
use worktree::Loss;
use worktree::{Worktree, WorktreeId};

/// What the tab of the page in the center shows. Files and diffs have tabs next to it, a thread is
/// in the panel on the right.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum View {
    /// The first page of the workspace.
    #[default]
    Overview,
    /// The project the user has entered.
    Project,
    /// A page of the documentation.
    Page {
        /// Of the workspace or of a project.
        scope: Scope,
        /// The path of its template in the folder of the scope.
        id: String,
        /// What its tab says.
        title: String,
    },
    /// The steps and the runs of a workflow.
    Workflow(WorkflowId),
    /// What is wrong in the code and in the application.
    Problems,
    /// The settings and the keys.
    Settings,
}

/// What the sidebar shows between its header and its footer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Panel {
    /// The projects, worktrees and what leads to the rest.
    #[default]
    Main,
    /// The tree of files.
    FileExplorer,
    /// Search in the contents of files.
    Search,
    /// The changes in git and the commit.
    Changes,
    /// The places that a language server has named, such as the references to a name.
    Places,
    /// The documentation of the workspace.
    Pages,
    /// The workflows of the workspace.
    Workflows,
    /// What is in the project that the user has entered.
    Project,
    /// The documentation of that project.
    ProjectPages,
}

/// What a tab in the center shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabKind {
    /// The editor of a file.
    File,
    /// The difference of a file from the last commit.
    Diff,
    /// What Claude has changed in a file by one call or one turn. It does not change any more, so it stays
    /// after a commit and after later edits. The number is only of this run of the application.
    Edit(u32),
    /// The editor of a workflow. The number is that of its draft.
    Workflow(u32),
}

impl TabKind {
    /// Whether it shows a patch.
    #[must_use]
    pub fn is_diff(self) -> bool {
        matches!(self, Self::Diff | Self::Edit(_))
    }
}

/// The tab of a file or of a diff. It carries its folder, so files of different worktrees can be
/// next to each other.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EditorTab {
    /// The folder that its path is from, a main folder or a worktree.
    pub cwd: PathBuf,
    /// The path from `cwd`.
    pub path: String,
    /// What of the file it shows.
    pub kind: TabKind,
}

impl EditorTab {
    /// The path of the diff of all changes.
    pub const ALL: &'static str = "";

    /// The tab of a file.
    #[must_use]
    pub fn of(file: FileId) -> Self {
        let FileId { cwd, path } = file;
        let kind = TabKind::File;
        Self { cwd, path, kind }
    }

    /// The file whose text it has. `None` for a tab of another kind.
    #[must_use]
    pub fn file(&self) -> Option<FileId> {
        (self.kind == TabKind::File).then(|| FileId {
            cwd: self.cwd.clone(),
            path: self.path.clone(),
        })
    }

    /// The name of the file. A workflow has its own, see [`crate::WindowState::tab_name`].
    #[must_use]
    pub fn name(&self) -> &str {
        match (self.kind, self.path.as_str()) {
            (TabKind::Diff, Self::ALL) => "All Changes",
            (_, path) => path.rsplit('/').next().unwrap_or(path),
        }
    }
}

/// A program that ends with its terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProgram {
    pub(crate) terminal: terminal::Id,
    /// As the system calls it.
    pub name: String,
}

/// What the user has asked for that closes files or ends programs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Leaving {
    Tab(EditorTab),
    Terminal(terminal::Id),
    /// A switch to another workspace.
    Workspace(Workspace),
    RemovedWorkspace(WorkspaceId),
    RemovedWorktree(RemovedWorktree),
    Window,
}

/// A worktree that is to go, and what the user has agreed to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RemovedWorktree {
    pub worktree: Worktree,
    /// What goes with it, and whether its branch goes too. `None` until the user has answered.
    pub agreed: Option<(Loss, bool)>,
}

/// Texts, the work of Claude or a program in a terminal would be lost, so the user is asked first.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// The paths of the files.
    pub files: Vec<String>,
    /// The threads whose Claude would end in the middle of something.
    pub threads: Vec<Thread>,
    /// What runs in the terminals and would end.
    pub programs: Vec<RunningProgram>,
    /// The runs of workflows that would end, and cannot go on later.
    pub runs: Vec<BusyRun>,
    /// The worktree that is to be removed, and what would be lost with it. It is asked about always.
    pub worktree: Option<(Worktree, Loss)>,
    pub(crate) leaving: Leaving,
    /// The numbers of the texts that the answer is about.
    pub(crate) asked: Vec<(EditorTab, u64)>,
}

/// What the user says to a [`Question`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Save the files, then go on.
    Save,
    /// Go on without them.
    Discard,
    /// A worktree is removed with its branch.
    DiscardWithBranch,
    /// Stay.
    Cancel,
}

/// Changes are to be thrown away, and the user is asked first.
#[derive(Clone, Debug, PartialEq)]
pub struct ThrowAway {
    pub(crate) cwd: PathBuf,
    /// What would be gone.
    pub changes: Vec<Change>,
    /// The files whose text in the editor is not saved. That one stays there.
    pub unsaved: Vec<String>,
}

/// A place the arrows back and forward can return to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Location {
    /// The project the user was in.
    pub project: Option<ProjectId>,
    /// What was in the tab of the page.
    pub view: View,
    /// The place in a file that the user has jumped from.
    pub file: Option<FilePlace>,
}

/// A place in a file, in characters and from one.
#[derive(Clone, Debug, PartialEq)]
pub struct FilePlace {
    /// Whose editor it is.
    pub tab: EditorTab,
    /// From one.
    pub line: usize,
    /// In characters, from one.
    pub column: usize,
}

/// The place that the editor is to jump to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reveal {
    /// The line and the column, in characters and from one.
    Place(usize, usize),
    /// As a language server says it. Only the text of the file tells the character.
    Server(Utf16Position),
}

/// Where the window is, in the coordinates of its display.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// The UUID of the display, its other ids change with a restart of the system.
    pub display: Option<String>,
    /// From the left edge of the display, in pixels.
    pub x: f32,
    /// From its upper edge.
    pub y: f32,
    /// In pixels.
    pub width: f32,
    /// In pixels.
    pub height: f32,
    /// Whether it fills the display. The rest is then its place without that.
    pub is_fullscreen: bool,
}

/// The sizes in pixels that the user has given to the panels, `None` is the default one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelSizes {
    /// Of the panel with the terminals.
    pub bottom_height: Option<f32>,
    /// Of the panel with the thread.
    pub thread_width: Option<f32>,
}

/// What the window remembers of itself. The parts hold the rest.
#[derive(Default)]
pub struct Data {
    /// The selected workspace. `None` until they are loaded or when there is none.
    pub workspace: Option<Workspace>,
    /// The id of the workspace that was selected last, in the last run too.
    pub(crate) last_workspace: Option<String>,
    /// The project the user has entered.
    pub project: Option<ProjectId>,
    /// What is in the tab of the page.
    pub view: View,
    /// What is in the sidebar.
    pub panel: Panel,
    /// Whether the sidebar is hidden.
    pub is_sidebar_collapsed: bool,
    /// The bottom panel with the terminals.
    pub is_bottom_open: bool,
    /// What the user has dragged them to.
    pub panel_sizes: PanelSizes,
    pub(crate) place: Option<WindowPlace>,
    /// The way the user came here.
    pub back: Vec<Location>,
    /// Where they returned from.
    pub forward: Vec<Location>,
    pub(crate) location: Location,

    /// The thread selected for the panel on the right. It stays selected when the panel is closed.
    pub selected_thread: Option<ThreadId>,
    /// Whether the panel on the right is seen.
    pub is_thread_open: bool,
    /// The id of the thread that was in the panel last, in the last run too. `None` when it was closed.
    pub(crate) last_thread: Option<String>,

    /// The worktree that the Explorer, search, git, tasks and new terminals work over. `None` is
    /// the main folder of the workspace.
    pub root: Option<WorktreeId>,
    /// Its folder.
    pub(crate) root_cwd: Option<PathBuf>,
    /// The folder that is to be the root once the worktrees are known, such as after a start.
    pub(crate) wanted_root: Option<PathBuf>,
    /// The tabs of files, diffs and workflows.
    pub tabs: Vec<EditorTab>,
    /// The index of the selected one. `None` is the tab of the page.
    pub tab: Option<usize>,
    /// The edits of Claude that have a tab, by the number in its kind.
    pub(crate) edits: HashMap<u32, FileEdit>,
    /// What the user has to answer before changes are thrown away.
    pub throw_away: Option<ThrowAway>,
    /// What the user has to answer before unsaved files are closed.
    pub question: Option<Question>,
    /// The line and the column the editor is to jump to once the file is loaded, from one.
    pub reveal: Option<Reveal>,
    /// How many characters from there it is to select.
    pub(crate) reveal_length: usize,
    /// The tabs in the order they were seen, the last one first. The closed ones too.
    pub recent_tabs: Vec<EditorTab>,

    /// What the next run of a workflow will work over.
    pub run_project: Option<ProjectId>,
    /// The worktree of that project, `None` is the main folder.
    pub run_worktree: Option<WorktreeId>,
}

impl Data {
    /// The folder the tools work over: the selected worktree, or else the main folder.
    #[must_use]
    pub fn cwd(&self) -> Option<PathBuf> {
        let root = self.root_cwd.as_ref();
        root.or(self.workspace.as_ref().map(|it| &it.cwd)).cloned()
    }

    /// The selected tab, `None` when it is that of the page.
    #[must_use]
    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.tabs.get(self.tab?)
    }

    /// The whole path of the file in the selected tab. A diff of all changes has none.
    #[must_use]
    pub fn active_path(&self) -> Option<PathBuf> {
        let tab = self.active_tab().filter(|it| it.path != EditorTab::ALL)?;
        Some(tab.cwd.join(&tab.path))
    }

    /// The folder of the worktree that is the root, for the next start.
    pub(crate) fn root_folder(&self) -> Option<PathBuf> {
        self.root_cwd.clone().or_else(|| self.wanted_root.clone())
    }

    /// The thread that is seen in the panel.
    #[must_use]
    pub fn shown_thread(&self) -> Option<&ThreadId> {
        self.selected_thread
            .as_ref()
            .filter(|_| self.is_thread_open)
    }

    /// What is added to a problem. Without the texts of documents and messages, those would flood
    /// the journal.
    pub fn snapshot(&self) -> Value {
        json!({
            "workspace": self.workspace.as_ref().map(|it| it.id.as_str()),
            "project": self.project.as_ref().map(ProjectId::as_str),
            "view": format!("{:?}", self.view),
            "panel": format!("{:?}", self.panel),
            "sidebar_collapsed": self.is_sidebar_collapsed,
            "bottom_open": self.is_bottom_open,
            "thread": self.selected_thread.as_ref().map(ThreadId::as_str),
            "thread_open": self.is_thread_open,
            "root": self.root.as_ref().map(WorktreeId::as_str),
            "tabs": self.tabs.iter().map(|it| format!("{:?} {}", it.kind, it.path)).collect::<Vec<_>>(),
            "tab": self.tab,
            "history": [self.back.len(), self.forward.len()],
            "run_project": self.run_project.as_ref().map(ProjectId::as_str),
            "run_worktree": self.run_worktree.as_ref().map(WorktreeId::as_str),
        })
    }
}
