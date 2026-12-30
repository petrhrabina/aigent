//! The data of the application and questions about them.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use document::{Document, DocumentState};
use domain::{
    BackendError, BrickInfo, BusyRun, Change, ContextPage, Feature, FileEdit,
    FileMatches, GitStatus, PageContent, PageScope, Patch, Place, Profile, Project,
    ProjectId, Run, RunId, SchemaInfo, SearchId, SearchQuery, ServerWork, State,
    Symbol, TaskInfo, TerminalId, Thread, ThreadDetail, ThreadId, ThreadStatus,
    Utf16Position, Workflow, WorkflowId, Workspace, WorkspaceId, Worktree,
    WorktreeId, WorktreeLoss, main_thread, place,
};
use futures::channel::oneshot;
use gpui_kit::{Entity, Subscription, Task};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings::{Configuration, Settings};
use terminal::Terminal;

use crate::code_data::{CodeProblems, Places, SymbolsOf};
use crate::definition::WorkflowDraft;

/// What the backend has loaded, with its error.
pub type Loadable<T> = loadable::Loadable<T, BackendError>;

/// How many last used threads have a tab. Each one costs time in every frame.
const TABS: usize = 20;

/// What the tab of the page in the center shows. Files and diffs have tabs next to it, a thread is
/// in the panel on the right.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum View {
    #[default]
    Overview,
    /// The project the user has entered.
    Project,
    Page {
        scope: PageScope,
        id: String,
        title: String,
    },
    Workflow(WorkflowId),
    Problems,
    Settings,
}

/// What the sidebar shows between its header and its footer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Panel {
    #[default]
    Main,
    FileExplorer,
    /// Search in the contents of files.
    Search,
    /// The changes in git and the commit.
    Changes,
    /// The places that a language server has named, such as the references to a name.
    Places,
    Pages,
    Workflows,
    Project,
    ProjectPages,
}

impl Panel {
    /// What the backend has to offer for the panel to have something in it.
    pub(crate) fn feature(self) -> Option<Feature> {
        Some(match self {
            Self::Main => return None,
            Self::FileExplorer => Feature::Files,
            Self::Search => Feature::TextSearch,
            Self::Changes => Feature::Changes,
            Self::Places => Feature::LanguageServers,
            Self::Pages | Self::ProjectPages => Feature::Pages,
            Self::Workflows => Feature::Workflows,
            Self::Project => Feature::Projects,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabKind {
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
    pub cwd: PathBuf,
    /// The path from `cwd`.
    pub path: String,
    pub kind: TabKind,
}

impl EditorTab {
    /// The path of the diff of all changes.
    pub const ALL: &'static str = "";

    /// The name of the file. A workflow has its own, see [`Data::tab_name`].
    #[must_use]
    pub fn name(&self) -> &str {
        match (self.kind, self.path.as_str()) {
            (TabKind::Diff, Self::ALL) => "All Changes",
            (_, path) => path.rsplit('/').next().unwrap_or(path),
        }
    }
}

/// The document of a tab. It is open as long as the tab is, whichever one is selected.
pub struct OpenFile {
    pub document: Loadable<Entity<Document>>,
    /// That of the document, so that the views need not ask it.
    pub state: DocumentState,
    /// The load, and then the watch of the document. Both end with the tab.
    pub(crate) opening: Option<Task<()>>,
    pub(crate) watch: Option<[Subscription; 3]>,
    /// Those who wait for the end of the load.
    pub(crate) waiting: Vec<oneshot::Sender<()>>,
}

/// The open files by their tabs.
pub(crate) type Files = HashMap<EditorTab, OpenFile>;

/// A terminal of any workspace. Its program goes on while another workspace is shown.
pub struct OpenTerminal {
    pub id: TerminalId,
    pub workspace: WorkspaceId,
    pub terminal: Entity<Terminal>,
    /// The main folder or the worktree it was opened over.
    pub(crate) cwd: PathBuf,
    /// Where its shell begins.
    pub(crate) folder: PathBuf,
    pub(crate) _watch: Subscription,
}

/// How the terminals of a workspace stood, for the next start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TerminalLayout {
    /// In the shape of the view. It names the terminals by their ids of that time.
    pub panels: Value,
    /// The folders of the shells by those ids. A task is not here, it does not run again by itself.
    pub folders: BTreeMap<String, PathBuf>,
}

/// A program that ends with its terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProgram {
    pub(crate) terminal: TerminalId,
    pub name: String,
}

/// What the user has asked for that closes files or ends programs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Leaving {
    Tab(EditorTab),
    Terminal(TerminalId),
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
    pub agreed: Option<(WorktreeLoss, bool)>,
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
    pub worktree: Option<(Worktree, WorktreeLoss)>,
    pub(crate) leaving: Leaving,
    /// The numbers of the texts that the answer is about.
    pub(crate) asked: Vec<(EditorTab, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    /// A worktree is removed with its branch.
    DiscardWithBranch,
    Cancel,
}

/// Changes are to be thrown away, and the user is asked first.
#[derive(Clone, Debug, PartialEq)]
pub struct ThrowAway {
    pub(crate) cwd: PathBuf,
    pub changes: Vec<Change>,
    /// The files whose text in the editor is not saved. That one stays there.
    pub unsaved: Vec<String>,
}

/// A place the arrows back and forward can return to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Location {
    pub project: Option<ProjectId>,
    pub view: View,
    /// The place in a file that the user has jumped from.
    pub file: Option<FilePlace>,
}

/// A place in a file, in characters and from one.
#[derive(Clone, Debug, PartialEq)]
pub struct FilePlace {
    pub tab: EditorTab,
    pub line: usize,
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
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub is_fullscreen: bool,
}

/// The sizes in pixels that the user has given to the panels, `None` is the default one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelSizes {
    pub bottom_height: Option<f32>,
    pub thread_width: Option<f32>,
}

/// What was found in the contents of files. It comes by parts while the search runs.
#[derive(Default)]
pub struct TextSearch {
    pub files: Vec<FileMatches>,
    /// How many matches there are in `files`.
    pub matches: usize,
    pub state: SearchState,
    /// `files` are of the query before this one. They stay in sight until the first ones of this
    /// one come, or the list would blink with each letter.
    pub is_old: bool,
    /// Grows whenever `files` is another.
    pub version: usize,
    /// The folder and the number of the search that runs.
    pub(crate) running: Option<(PathBuf, SearchId)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SearchState {
    /// There is nothing to search for.
    #[default]
    Idle,
    Running,
    /// It was stopped before its end, as nobody saw it. It starts again with the panel.
    Stopped,
    Done {
        /// There are more matches than those in `files`.
        has_more: bool,
    },
    /// The regular expression is wrong, and why.
    BadPattern(String),
    Failed(BackendError),
}

impl TextSearch {
    pub(crate) fn is_running(&self, id: SearchId) -> bool {
        self.running.as_ref().is_some_and(|(_, it)| *it == id)
    }

    pub(crate) fn forget_files(&mut self) {
        self.files.clear();
        self.matches = 0;
        self.is_old = false;
        self.version += 1;
    }

    /// For the journal, without what was searched for.
    fn summary(&self) -> String {
        let state = match &self.state {
            SearchState::BadPattern(_) => "bad pattern".to_string(),
            state => format!("{state:?}"),
        };
        format!(
            "{state}, {} matches in {} files",
            self.matches,
            self.files.len()
        )
    }
}

/// What the palette searches for among the symbols.
#[derive(Default)]
pub struct SymbolSearch {
    /// `None` while it does not.
    pub query: Option<(SymbolsOf, String)>,
    /// Those of the last query stay until the next ones are known.
    pub found: Loadable<Vec<Symbol>>,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each belongs to another part of the window"
)]
pub struct Data {
    /// What holds now. A change in the window is here before it is in the file.
    pub settings: Arc<Settings>,
    /// The files of the settings and the keys, as the backend has read them the last time.
    pub configuration: Arc<Configuration>,
    /// What is wrong in the files that the user writes by hand, by what they are called.
    pub mistakes: BTreeMap<&'static str, Vec<String>>,
    pub workspaces: Loadable<Vec<Workspace>>,
    pub profiles: Loadable<Vec<Profile>>,
    pub projects: Loadable<Vec<Project>>,
    pub worktrees: Loadable<Vec<Worktree>>,
    /// The worktrees whose removal is under way. A large folder takes a while.
    pub removed_worktrees: Vec<WorktreeId>,
    pub threads: Loadable<Vec<Thread>>,
    pub workflows: Loadable<Vec<Arc<Workflow>>>,
    pub runs: Loadable<Vec<Run>>,
    /// What steps are made of. Loaded with the first editor of a workflow.
    pub bricks: Loadable<Vec<BrickInfo>>,
    /// The schemas that a step can name.
    pub schemas: Loadable<Vec<SchemaInfo>>,
    /// The workflows in the editor, by the numbers of their tabs.
    pub(crate) workflow_drafts: BTreeMap<u32, WorkflowDraft>,

    /// The selected workspace. `None` until they are loaded or when there is none.
    pub workspace: Option<Workspace>,
    /// The id of the workspace that was selected last, in the last run too.
    pub(crate) last_workspace: Option<String>,
    pub profile: Option<Profile>,
    /// The project the user has entered.
    pub project: Option<ProjectId>,
    pub view: View,
    pub panel: Panel,
    pub is_sidebar_collapsed: bool,
    /// The bottom panel with the terminals.
    pub is_bottom_open: bool,
    pub panel_sizes: PanelSizes,
    pub(crate) place: Option<WindowPlace>,
    /// The way the user came here, and where they returned from.
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
    pub(crate) location: Location,

    /// The thread selected for the panel on the right. It stays selected when the panel is closed.
    pub selected_thread: Option<ThreadId>,
    pub is_thread_open: bool,
    /// The contents of the selected thread.
    pub thread: Loadable<ThreadDetail>,
    /// The id of the thread that was in the panel last, in the last run too. `None` when it was closed.
    pub(crate) last_thread: Option<String>,
    /// The threads of the other workspaces, as they were when the palette was opened.
    pub threads_elsewhere: Vec<(Workspace, Vec<Thread>)>,

    /// The contents of the open page. They stay in sight while they are read again.
    pub page: Loadable<Arc<PageContent>>,
    /// Grows whenever the pages of the shown workspace or of its projects can be others. A tree of pages
    /// that was loaded at another number is old.
    pub pages_version: usize,
    pub context: Loadable<Vec<ContextPage>>,

    /// The worktree that the Explorer, search, git, tasks and new terminals work over. `None` is
    /// the main folder of the workspace.
    pub root: Option<WorktreeId>,
    /// The folder that is to be the root once the worktrees are known, such as after a start.
    pub(crate) wanted_root: Option<PathBuf>,
    pub git: Loadable<GitStatus>,
    /// Grows with each change of the files in that folder. A tree of files that was loaded at
    /// another number is old.
    pub files_version: usize,
    pub tasks: Loadable<Vec<TaskInfo>>,
    /// The errors and warnings in the code. The problems of the application itself are in
    /// `diagnostics()`.
    pub code_problems: CodeProblems,
    /// What the language servers of the folder are at, the one that says the most first.
    pub server_works: Vec<ServerWork>,
    pub places: Places,
    pub symbols: SymbolSearch,
    pub search_query: SearchQuery,
    pub search: TextSearch,
    /// The terminals of all workspaces, in the order they were opened.
    pub terminals: Vec<OpenTerminal>,
    /// The one of the shown workspace the user was in last.
    pub terminal: Option<TerminalId>,
    /// How they stand in the panel, by the id of the workspace.
    pub(crate) terminal_layouts: BTreeMap<String, TerminalLayout>,

    /// The tabs of files and diffs, and the index of the selected one. `None` is the tab of the
    /// page.
    pub tabs: Vec<EditorTab>,
    pub tab: Option<usize>,
    /// The documents of the tabs of files that were shown already.
    pub(crate) files: Files,
    /// The patches of the tabs of diffs that were shown already.
    pub(crate) diffs: HashMap<EditorTab, Loadable<Arc<Patch>>>,
    /// The edits of Claude that have a tab, by the number in its kind.
    pub(crate) edits: HashMap<u32, FileEdit>,
    /// A commit is under way, with the hooks of the repository.
    pub committing: bool,
    /// Why the last commit was not made, until the next one.
    pub commit_error: Option<BackendError>,
    /// What the user has to answer before changes are thrown away.
    pub throw_away: Option<ThrowAway>,
    /// What the user has to answer before unsaved files are closed.
    pub question: Option<Question>,
    /// The line and the column the editor is to jump to once the file is loaded, from one.
    pub reveal: Option<Reveal>,
    /// How many characters from there it is to select.
    pub(crate) reveal_length: usize,
    /// What the palette searches for in the names of files, `None` while it does not, and the paths
    /// that it found. Those of the last query stay until the next ones are known.
    pub file_query: Option<String>,
    pub found_files: Loadable<Vec<String>>,
    /// The tabs in the order they were seen, the last one first. The closed ones too.
    pub recent_tabs: Vec<EditorTab>,

    /// What the next run of a workflow will work over.
    pub run_project: Option<ProjectId>,
    pub run_worktree: Option<WorktreeId>,
    /// The run that is open on the page of the workflow.
    pub run: Option<RunId>,
    /// All that is known of it, the list has less.
    pub whole_run: Loadable<Run>,
}

impl Data {
    /// The title of the open page, it is on its tab.
    #[must_use]
    pub fn title(&self) -> String {
        match &self.view {
            View::Overview => "Overview".into(),
            View::Project => self
                .current_project()
                .map_or_else(|| "Project".into(), |project| project.name.clone()),
            View::Page { title, .. } => match self.page.ready() {
                Some(page) => page.title.clone(),
                None => title.clone(),
            },
            View::Workflow(id) => self
                .find_workflow(id)
                .map(|it| it.name.clone())
                // One that was removed is known only by its runs.
                .or_else(|| self.shown_run().map(|it| it.workflow.name.clone()))
                .unwrap_or_else(|| "Workflow".into()),
            View::Problems => "Problems".into(),
            View::Settings => "Settings".into(),
        }
    }

    /// The folder the tools work over: the selected worktree, or else the main folder.
    #[must_use]
    pub fn cwd(&self) -> Option<PathBuf> {
        let worktree = self.root.as_ref().and_then(|id| self.find_worktree(id));
        match worktree {
            Some(worktree) => Some(worktree.cwd.clone()),
            None => self.workspace.as_ref().map(|it| it.cwd.clone()),
        }
    }

    /// The index next to the workspace in the list, `None` when it is the first or the last.
    #[must_use]
    pub fn workspace_neighbour(
        &self,
        workspace: &WorkspaceId,
        is_up: bool,
    ) -> Option<usize> {
        let workspaces = self.workspaces.items();
        let index = workspaces.iter().position(|it| it.id == *workspace)?;
        if is_up {
            index.checked_sub(1)
        } else {
            Some(index + 1).filter(|next| *next < workspaces.len())
        }
    }

    #[must_use]
    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.tabs.get(self.tab?)
    }

    /// The name on the tab.
    #[must_use]
    pub fn tab_name(&self, tab: &EditorTab) -> String {
        match tab.kind {
            TabKind::Workflow(number) => {
                let draft = self.workflow_drafts.get(&number);
                draft.map_or("Workflow", |it| it.name()).to_string()
            }
            _ => tab.name().to_string(),
        }
    }

    /// The workflow in the editor that is selected, with the number of its draft.
    #[must_use]
    pub fn active_draft(&self) -> Option<(u32, &WorkflowDraft)> {
        match self.active_tab()?.kind {
            TabKind::Workflow(number) => self.draft(number).map(|it| (number, it)),
            _ => None,
        }
    }

    #[must_use]
    pub fn draft(&self, number: u32) -> Option<&WorkflowDraft> {
        self.workflow_drafts.get(&number)
    }

    /// Whether the selected tab has something to save.
    #[must_use]
    pub fn can_save(&self) -> bool {
        let draft = self.active_draft();
        self.active_file().is_some_and(|it| it.state.can_save())
            || draft.is_some_and(|(_, it)| it.is_unsaved() && !it.is_saving)
    }

    /// The schema of the name.
    #[must_use]
    pub fn find_schema(&self, name: &str) -> Option<&Value> {
        let mut schemas = self.schemas.items().iter();
        schemas.find(|it| it.name == name).map(|it| &it.schema)
    }

    /// The document of the selected tab. `None` for a tab of another kind.
    #[must_use]
    pub fn active_file(&self) -> Option<&OpenFile> {
        self.file_of(self.active_tab()?)
    }

    #[must_use]
    pub fn file_of(&self, tab: &EditorTab) -> Option<&OpenFile> {
        self.files.get(tab)
    }

    /// The patch of the selected tab. `None` for a tab of another kind.
    #[must_use]
    pub fn active_diff(&self) -> Option<&Loadable<Arc<Patch>>> {
        self.diffs.get(self.active_tab()?)
    }

    /// The path of the file in the selected edit of Claude, when it can be opened as it is now.
    #[must_use]
    pub fn file_of_edit(&self) -> Option<&str> {
        let tab = self.active_tab()?;
        let patch = self.diffs.get(tab)?.ready()?;
        let file = patch.files.first()?;
        matches!(tab.kind, TabKind::Edit(_)).then_some(&file.path)
    }

    /// Whether that file differs from the last commit. It is known only of the folder the tools work over.
    #[must_use]
    pub fn is_edited_file_changed(&self) -> bool {
        let Some(path) = self.file_of_edit() else {
            return false;
        };
        let mut changes = self.git.ready().into_iter().flat_map(|it| &it.changes);
        self.active_tab().map(|it| &it.cwd) == self.cwd().as_ref()
            && changes.any(|it| it.path == path)
    }

    /// The folder of the file, and its path from there: the closest one of the workspace and its worktrees.
    /// A file outside of them has its whole path. `cwd` is the folder of the thread.
    pub(crate) fn place_of_file(
        &self,
        cwd: &Path,
        path: &Path,
    ) -> (PathBuf, String) {
        let path = cwd.join(path);
        let worktrees = self.worktrees.items().iter();
        let worktrees = worktrees.filter(|it| !it.missing).map(|it| &it.cwd);
        let folders = worktrees.chain(self.workspace.as_ref().map(|it| &it.cwd));
        let folders = folders.filter(|it| path.starts_with(it));
        let closest = folders.max_by_key(|it| it.components().count());
        let from = |folder: &Path| path.strip_prefix(folder).ok()?.to_str();
        match closest.and_then(|it| Some((it.clone(), from(it)?.to_string()))) {
            Some(place) => place,
            None => (cwd.to_path_buf(), path.to_string_lossy().into_owned()),
        }
    }

    /// Whether the file of the folder the tools work over is open with a text that is not saved.
    #[must_use]
    pub fn is_unsaved(&self, path: &str) -> bool {
        let files = self.files.iter().filter(|(_, it)| it.state.is_unsaved);
        let mut files = files.filter(|(tab, _)| tab.path == path);
        files.any(|(tab, _)| Some(&tab.cwd) == self.cwd().as_ref())
    }

    pub fn has_unsaved_files(&self) -> bool {
        self.files.values().any(|it| it.state.is_unsaved)
            || self.workflow_drafts.values().any(WorkflowDraft::is_unsaved)
    }

    /// The whole path of the file in the selected tab. A diff of all changes has none.
    #[must_use]
    pub fn active_path(&self) -> Option<PathBuf> {
        let tab = self.active_tab().filter(|it| it.path != EditorTab::ALL)?;
        Some(tab.cwd.join(&tab.path))
    }

    /// The open thread, when Claude works in it.
    #[must_use]
    pub fn working_thread(&self) -> Option<&ThreadId> {
        let thread = self.find_thread(self.shown_thread()?)?;
        (thread.status == ThreadStatus::Working).then_some(&thread.id)
    }

    #[must_use]
    pub fn find_terminal(&self, id: &TerminalId) -> Option<&OpenTerminal> {
        self.terminals.iter().find(|it| it.id == *id)
    }

    /// The terminals of a workspace, in the order they were opened.
    pub fn terminals_of(
        &self,
        workspace: &WorkspaceId,
    ) -> impl DoubleEndedIterator<Item = &OpenTerminal> {
        let terminals = self.terminals.iter();
        terminals.filter(move |it| it.workspace == *workspace)
    }

    #[must_use]
    pub fn current_project(&self) -> Option<&Project> {
        self.find_project(self.project.as_ref()?)
    }

    #[must_use]
    pub fn find_project(&self, id: &ProjectId) -> Option<&Project> {
        self.projects.items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn find_worktree(&self, id: &WorktreeId) -> Option<&Worktree> {
        self.worktrees.items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn find_thread(&self, id: &ThreadId) -> Option<&Thread> {
        self.threads.items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn find_workflow(&self, id: &WorkflowId) -> Option<&Arc<Workflow>> {
        self.workflows.items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn find_run(&self, id: &RunId) -> Option<&Run> {
        self.runs.items().iter().find(|it| it.id == *id)
    }

    /// The run that is open, whole once it is read.
    #[must_use]
    pub fn shown_run(&self) -> Option<&Run> {
        let id = self.run.as_ref()?;
        let whole = self.whole_run.ready().filter(|it| it.id == *id);
        whole.or_else(|| self.find_run(id))
    }

    #[must_use]
    pub fn worktrees_of(&self, project: &ProjectId) -> Vec<&Worktree> {
        let worktrees = self.worktrees.items().iter();
        worktrees
            .filter(|it| it.project.as_ref() == Some(project))
            .collect()
    }

    /// The worktrees that nobody has put in a project.
    #[must_use]
    pub fn loose_worktrees(&self) -> Vec<&Worktree> {
        let worktrees = self.worktrees.items().iter();
        worktrees.filter(|it| it.project.is_none()).collect()
    }

    /// The folder of the worktree that is the root, for the next start.
    pub(crate) fn root_folder(&self) -> Option<PathBuf> {
        let root = self.root.as_ref().and_then(|id| self.find_worktree(id));
        root.map(|it| it.cwd.clone())
            .or_else(|| self.wanted_root.clone())
    }

    #[must_use]
    pub fn runs_of(&self, project: &ProjectId) -> Vec<&Run> {
        let runs = self.runs.items().iter();
        runs.filter(|it| it.project == *project).collect()
    }

    /// The threads and their places. Without the worktrees a place would be wrong, so it waits for
    /// both.
    #[must_use]
    pub fn placed_threads(&self) -> Loadable<Vec<(&Thread, Place)>> {
        match (&self.threads, &self.worktrees) {
            (Loadable::Failed(error), _) | (_, Loadable::Failed(error)) => {
                Loadable::Failed(error.clone())
            }
            (Loadable::Ready(threads), Loadable::Ready(worktrees)) => {
                Loadable::Ready(
                    threads
                        .iter()
                        .map(|thread| (thread, place(thread, worktrees)))
                        .collect(),
                )
            }
            _ => Loadable::Loading,
        }
    }

    /// The threads of a project that are not archived, those outside of its worktrees too.
    #[must_use]
    pub fn threads_of(&self, project: &ProjectId) -> Vec<(&Thread, Place)> {
        let Loadable::Ready(threads) = self.placed_threads() else {
            return Vec::new();
        };
        threads
            .into_iter()
            .filter(|(thread, place)| {
                !thread.archived && place.project() == Some(project)
            })
            .collect()
    }

    /// The thread that is seen in the panel.
    #[must_use]
    pub fn shown_thread(&self) -> Option<&ThreadId> {
        self.selected_thread
            .as_ref()
            .filter(|_| self.is_thread_open)
    }

    /// The tabs of the status bar: the threads of the whole workspace that are not archived, the
    /// oldest first. The order is that of their creation, a message does not move the tab of its
    /// thread. A folder can have hundreds of threads, so only the last used are there (`TABS`), the one in
    /// the panel, and those that want the user to know of them.
    #[must_use]
    pub fn thread_tabs(&self) -> Vec<&Thread> {
        let threads = self.threads.items().iter();
        let mut tabs: Vec<_> = threads.filter(|it| !it.archived).collect();
        tabs.sort_by_key(|it| std::cmp::Reverse(it.modified));
        let mut index = 0;
        tabs.retain(|it| {
            index += 1;
            index <= TABS
                || it.unread
                || it.status != ThreadStatus::Idle
                || self.shown_thread() == Some(&it.id)
        });
        tabs.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        tabs
    }

    /// How many threads that are not archived have no tab.
    #[must_use]
    pub fn threads_without_tab(&self) -> usize {
        let threads = self.threads.items().iter();
        let open = threads.filter(|it| !it.archived).count();
        open - self.thread_tabs().len()
    }

    /// The project a thread belongs to: by the folder, or else by the link.
    #[must_use]
    pub fn project_of(&self, thread: &Thread) -> Option<&Project> {
        let place = place(thread, self.worktrees.items());
        self.find_project(place.project()?)
    }

    /// The main thread of a worktree under the selected profile.
    #[must_use]
    pub fn main_thread_of(&self, worktree: &Worktree) -> Option<&Thread> {
        main_thread(worktree, self.threads.items())
    }

    /// The worktree whose main thread this is.
    #[must_use]
    pub fn worktree_of(&self, thread: &ThreadId) -> Option<&Worktree> {
        self.worktrees.items().iter().find(|worktree| {
            self.main_thread_of(worktree)
                .is_some_and(|main| main.id == *thread)
        })
    }

    /// The threads of a project that are not archived and are the main one of no worktree: moved to
    /// the project, from removed worktrees, and older ones from the disk.
    #[must_use]
    pub fn other_threads_of(&self, project: &ProjectId) -> Vec<(&Thread, Place)> {
        let mut threads = self.threads_of(project);
        threads.retain(|(thread, _)| self.worktree_of(&thread.id).is_none());
        threads
    }

    /// How many threads of a project wait for the user.
    #[must_use]
    pub fn waiting_in(&self, project: &ProjectId) -> usize {
        self.threads_of(project)
            .iter()
            .filter(|(thread, _)| thread.status == ThreadStatus::Waiting)
            .count()
    }

    #[must_use]
    pub fn running_run(&self) -> Option<&Run> {
        let mut runs = self.runs.items().iter();
        runs.find(|run| run.state == State::Running)
    }

    /// The files whose text is not simply that of the disk.
    fn file_states(&self) -> Value {
        let files = self.files.iter().filter(|(_, it)| {
            let is_plain = DocumentState {
                has_changes: it.state.has_changes,
                ..DocumentState::default()
            };
            it.state != is_plain
        });
        let files =
            files.map(|(tab, it)| (tab.path.clone(), format!("{:?}", it.state)));
        Value::Object(files.map(|(path, state)| (path, state.into())).collect())
    }

    /// What is added to a problem. Without the texts of documents and messages, those would flood
    /// the journal.
    pub fn snapshot(&self) -> Value {
        json!({
            "workspace": self.workspace.as_ref().map(|it| it.id.as_str()),
            "profile": self.profile.as_ref().map(|it| it.id.as_str()),
            "project": self.project.as_ref().map(ProjectId::as_str),
            "view": format!("{:?}", self.view),
            "panel": format!("{:?}", self.panel),
            "sidebar_collapsed": self.is_sidebar_collapsed,
            "bottom_open": self.is_bottom_open,
            "thread": self.selected_thread.as_ref().map(ThreadId::as_str),
            "thread_open": self.is_thread_open,
            "unread": self.threads.items().iter().filter(|it| it.unread).count(),
            "root": self.root.as_ref().map(WorktreeId::as_str),
            "tabs": self.tabs.iter().map(|it| format!("{:?} {}", it.kind, it.path)).collect::<Vec<_>>(),
            "tab": self.tab,
            "files": self.file_states(),
            "files_version": self.files_version,
            "pages_version": self.pages_version,
            "terminals": self.terminals.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(),
            "terminal": self.terminal.as_ref().map(TerminalId::as_str),
            "committing": self.committing,
            "search": self.search.summary(),
            "code_problems": [self.code_problems.errors, self.code_problems.warnings],
            "places": self.places.count,
            "settings": self.settings.different().collect::<Vec<_>>(),
            "history": [self.back.len(), self.forward.len()],
            "workflow_drafts": self.workflow_drafts.values()
                .map(|it| format!("{:?}, unsaved: {}", it.workflow, it.is_unsaved()))
                .collect::<Vec<_>>(),
            "run": self.run.as_ref().map(RunId::as_str),
            "run_project": self.run_project.as_ref().map(ProjectId::as_str),
            "run_worktree": self.run_worktree.as_ref().map(WorktreeId::as_str),
            "loaded": {
                "workspaces": self.workspaces.summary(),
                "profiles": self.profiles.summary(),
                "projects": self.projects.summary(),
                "worktrees": self.worktrees.summary(),
                "threads": self.threads.summary(),
                "workflows": self.workflows.summary(),
                "runs": self.runs.summary(),
                "tasks": self.tasks.summary(),
                "found_files": self.found_files.summary(),
                "git": self.git.status(),
            },
            "opened": {
                "thread": self.thread.status(),
                "page": self.page.status(),
                "file": self.active_file().map(|it| it.document.status()),
                "diff": self.active_diff().map(Loadable::status),
                "context": self.context.status(),
                "run": self.whole_run.status(),
            },
        })
    }
}
