use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
use floem::peniko::kurbo::Vec2;
use language::directory::Directory;
use rpc::plugin::VoltID;
use sha2::{Digest, Sha256};

use app_types::{
    doc::DocInfo,
    panel::{PanelOrder, StoredPanelOrder, kind::PanelKind},
    session::{
        AgentDrafts, AgentInfo, AgentThreads, AgentThreadsChange, ProjectsInfo,
        WorkspaceInfo,
    },
    window::{AppInfo, WindowInfo},
    workspace::LapceWorkspace,
};

const APP: &str = "app";
pub const WINDOW: &str = "window";
const WORKSPACE_INFO: &str = "workspace_info";
const WORKSPACE_FILES: &str = "workspace_files";
const PANEL_ORDERS: &str = "panel_orders";
const AGENT_THREADS: &str = "agent_threads";
const PROJECTS: &str = "projects";
const DISABLED_VOLTS: &str = "disabled_volts";
const AGENT: &str = "agent";
const AGENT_DRAFTS: &str = "agent_drafts";
const RECENT_WORKSPACES: &str = "recent_workspaces";

pub enum SaveEvent {
    App(AppInfo),
    Workspace(LapceWorkspace, WorkspaceInfo),
    RecentWorkspace(LapceWorkspace),
    Doc(DocInfo),
    DisabledVolts(Vec<VoltID>),
    WorkspaceDisabledVolts(Arc<LapceWorkspace>, Vec<VoltID>),
    PanelOrder(PanelOrder),
    AgentThreads(AgentThreadsChange),
    Agent(AgentInfo),
    Projects(ProjectsInfo),
    AgentDrafts(Arc<LapceWorkspace>, AgentDrafts),
    /// Answered once every event sent before it is written.
    #[cfg(feature = "test-support")]
    Written(Sender<()>),
}

static GLOBAL: OnceLock<Arc<LapceDb>> = OnceLock::new();

#[derive(Clone)]
pub struct LapceDb {
    pub folder: PathBuf,
    workspace_folder: PathBuf,
    pub save_tx: Sender<SaveEvent>,
}

impl LapceDb {
    /// Makes `db` the one [`LapceDb::global`] returns. Only the first call has an effect.
    pub fn set_global(db: Arc<LapceDb>) {
        // Set already: the first stays, as said above.
        let _ = GLOBAL.set(db);
    }

    /// The database set at launch.
    ///
    /// # Panics
    ///
    /// Before [`LapceDb::set_global`] has been called.
    pub fn global() -> Arc<LapceDb> {
        GLOBAL.get().expect("LapceDb is set at launch").clone()
    }

    pub fn new() -> Result<Self> {
        let folder = Directory::config_directory()
            .ok_or_else(|| anyhow!("can't get config directory"))?
            .join("db");
        let workspace_folder = folder.join("workspaces");
        make_folder(&workspace_folder);

        let (save_tx, save_rx) = unbounded();

        let db = Self {
            save_tx,
            workspace_folder,
            folder,
        };
        let local_db = db.clone();
        std::thread::Builder::new()
            .name("SaveEventHandler".to_owned())
            .spawn(move || -> Result<()> {
                loop {
                    let event = save_rx.recv()?;
                    let (what, saved) = match event {
                        SaveEvent::App(info) => {
                            ("the open windows", local_db.insert_app_info(info))
                        }
                        SaveEvent::Workspace(workspace, info) => (
                            "the state of a workspace",
                            local_db.insert_workspace(&workspace, &info),
                        ),
                        SaveEvent::RecentWorkspace(workspace) => (
                            "the recent workspaces",
                            local_db.insert_recent_workspace(workspace),
                        ),
                        SaveEvent::Doc(info) => (
                            "the place in a file it was left at",
                            local_db.insert_doc(&info),
                        ),
                        SaveEvent::DisabledVolts(volts) => (
                            "the disabled plugins",
                            local_db.insert_disabled_volts(volts),
                        ),
                        SaveEvent::WorkspaceDisabledVolts(workspace, volts) => (
                            "the disabled plugins of a workspace",
                            local_db
                                .insert_workspace_disabled_volts(workspace, volts),
                        ),
                        #[cfg(feature = "test-support")]
                        SaveEvent::Written(reply) => {
                            // The one who asked can have given up waiting.
                            let _ = reply.send(());
                            continue;
                        }
                        SaveEvent::AgentThreads(change) => (
                            "the state of the agent's threads",
                            local_db.change_agent_threads(change),
                        ),
                        SaveEvent::Agent(info) => {
                            ("the state of the agent", local_db.insert_agent(&info))
                        }
                        SaveEvent::Projects(projects) => {
                            ("the projects", local_db.insert_projects(&projects))
                        }
                        SaveEvent::AgentDrafts(workspace, drafts) => (
                            "the drafts of the agent",
                            local_db.insert_agent_drafts(&workspace, &drafts),
                        ),
                        SaveEvent::PanelOrder(order) => (
                            "the order of the panels",
                            local_db.insert_panel_orders(&order),
                        ),
                    };
                    if let Err(err) = saved {
                        tracing::warn!("{what} could not be saved: {err:#}");
                    }
                }
            })
            .unwrap();
        Ok(db)
    }

    /// Hands `event` to the thread that saves.
    fn save(&self, event: SaveEvent) {
        if let Err(err) = self.save_tx.send(event) {
            // It runs as long as Aigent, so it has panicked.
            tracing::error!(
                "nothing is saved for the next session, the thread that does it \
                 has ended: {err}"
            );
        }
    }

    pub fn get_disabled_volts(&self) -> Result<Vec<VoltID>> {
        let volts = std::fs::read_to_string(self.folder.join(DISABLED_VOLTS))?;
        let volts: Vec<VoltID> = serde_json::from_str(&volts)?;
        Ok(volts)
    }

    pub fn save_disabled_volts(&self, volts: Vec<VoltID>) {
        self.save(SaveEvent::DisabledVolts(volts));
    }

    pub fn save_workspace_disabled_volts(
        &self,
        workspace: Arc<LapceWorkspace>,
        volts: Vec<VoltID>,
    ) {
        self.save(SaveEvent::WorkspaceDisabledVolts(workspace, volts));
    }

    pub(crate) fn insert_disabled_volts(&self, volts: Vec<VoltID>) -> Result<()> {
        let volts = serde_json::to_string_pretty(&volts)?;
        std::fs::write(self.folder.join(DISABLED_VOLTS), volts)?;
        Ok(())
    }

    pub(crate) fn insert_workspace_disabled_volts(
        &self,
        workspace: Arc<LapceWorkspace>,
        volts: Vec<VoltID>,
    ) -> Result<()> {
        let folder = self
            .workspace_folder
            .join(workspace_folder_name(&workspace));
        make_folder(&folder);

        let volts = serde_json::to_string_pretty(&volts)?;
        std::fs::write(folder.join(DISABLED_VOLTS), volts)?;
        Ok(())
    }

    pub fn get_workspace_disabled_volts(
        &self,
        workspace: &LapceWorkspace,
    ) -> Result<Vec<VoltID>> {
        let folder = self.workspace_folder.join(workspace_folder_name(workspace));
        let volts = std::fs::read_to_string(folder.join(DISABLED_VOLTS))?;
        let volts: Vec<VoltID> = serde_json::from_str(&volts)?;
        Ok(volts)
    }

    pub fn recent_workspaces(&self) -> Result<Vec<LapceWorkspace>> {
        let workspaces =
            std::fs::read_to_string(self.folder.join(RECENT_WORKSPACES))?;
        let workspaces: Vec<LapceWorkspace> = serde_json::from_str(&workspaces)?;
        Ok(workspaces)
    }

    pub fn update_recent_workspace(&self, workspace: &LapceWorkspace) -> Result<()> {
        if workspace.path.is_none() {
            return Ok(());
        }
        self.save_tx
            .send(SaveEvent::RecentWorkspace(workspace.clone()))?;
        Ok(())
    }

    fn insert_recent_workspace(&self, workspace: LapceWorkspace) -> Result<()> {
        let mut workspaces =
            stored("the recent workspaces", self.recent_workspaces())
                .unwrap_or_default();

        let mut exits = false;
        for w in workspaces.iter_mut() {
            if w.path == workspace.path {
                w.last_open = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                exits = true;
                break;
            }
        }
        if !exits {
            let mut workspace = workspace;
            workspace.last_open = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            workspaces.push(workspace);
        }
        workspaces.sort_by_key(|w| -(w.last_open as i64));
        let workspaces = serde_json::to_string_pretty(&workspaces)?;
        std::fs::write(self.folder.join(RECENT_WORKSPACES), workspaces)?;

        Ok(())
    }

    pub fn get_workspace_info(
        &self,
        workspace: &LapceWorkspace,
    ) -> Result<WorkspaceInfo> {
        let info = std::fs::read_to_string(
            self.workspace_folder
                .join(workspace_folder_name(workspace))
                .join(WORKSPACE_INFO),
        )?;
        let mut info: WorkspaceInfo = serde_json::from_str(&info)?;
        info.panel = info.panel.migrated();
        Ok(info)
    }

    pub fn insert_workspace(
        &self,
        workspace: &LapceWorkspace,
        info: &WorkspaceInfo,
    ) -> Result<()> {
        let folder = self.workspace_folder.join(workspace_folder_name(workspace));
        make_folder(&folder);
        let workspace_info = serde_json::to_string_pretty(info)?;
        std::fs::write(folder.join(WORKSPACE_INFO), workspace_info)?;
        Ok(())
    }

    /// Waits until everything saved so far is on disk.
    #[cfg(feature = "test-support")]
    pub fn wait_until_written(&self) {
        let (reply, written) = unbounded();
        if self.save_tx.send(SaveEvent::Written(reply)).is_ok() {
            // An error means that the thread has ended: nothing more is written.
            let _ = written.recv();
        }
    }

    pub fn insert_app_info(&self, info: AppInfo) -> Result<()> {
        let info = serde_json::to_string_pretty(&info)?;
        std::fs::write(self.folder.join(APP), info)?;
        Ok(())
    }

    pub fn get_app(&self) -> Result<AppInfo> {
        let info = std::fs::read_to_string(self.folder.join(APP))?;
        let mut info: AppInfo = serde_json::from_str(&info)?;
        for window in info.windows.iter_mut() {
            if window.size.width < 10.0 {
                window.size.width = 800.0;
            }
            if window.size.height < 10.0 {
                window.size.height = 600.0;
            }
        }
        Ok(info)
    }

    pub fn get_window(&self) -> Result<WindowInfo> {
        let info = std::fs::read_to_string(self.folder.join(WINDOW))?;
        let mut info: WindowInfo = serde_json::from_str(&info)?;
        if info.size.width < 10.0 {
            info.size.width = 800.0;
        }
        if info.size.height < 10.0 {
            info.size.height = 600.0;
        }
        Ok(info)
    }

    /// What the Agent panel keeps for all workspaces.
    pub fn agent_info(&self) -> Result<AgentInfo> {
        let info = std::fs::read_to_string(self.folder.join(AGENT))?;
        Ok(serde_json::from_str(&info)?)
    }

    pub fn save_agent_info(&self, info: AgentInfo) {
        self.save(SaveEvent::Agent(info));
    }

    fn insert_agent(&self, info: &AgentInfo) -> Result<()> {
        let info = serde_json::to_string_pretty(info)?;
        std::fs::write(self.folder.join(AGENT), info)?;
        Ok(())
    }

    /// What was written in the Agent panel of the workspace and was not sent.
    pub fn agent_drafts(&self, workspace: &LapceWorkspace) -> Result<AgentDrafts> {
        let folder = self.workspace_folder.join(workspace_folder_name(workspace));
        let drafts = std::fs::read_to_string(folder.join(AGENT_DRAFTS))?;
        Ok(serde_json::from_str(&drafts)?)
    }

    pub fn save_agent_drafts(
        &self,
        workspace: Arc<LapceWorkspace>,
        drafts: AgentDrafts,
    ) {
        self.save(SaveEvent::AgentDrafts(workspace, drafts));
    }

    fn insert_agent_drafts(
        &self,
        workspace: &LapceWorkspace,
        drafts: &AgentDrafts,
    ) -> Result<()> {
        let folder = self.workspace_folder.join(workspace_folder_name(workspace));
        make_folder(&folder);
        let drafts = serde_json::to_string_pretty(drafts)?;
        std::fs::write(folder.join(AGENT_DRAFTS), drafts)?;
        Ok(())
    }

    pub fn get_panel_orders(&self) -> Result<PanelOrder> {
        let panel_orders = std::fs::read_to_string(self.folder.join(PANEL_ORDERS))?;
        let stored: StoredPanelOrder = serde_json::from_str(&panel_orders)?;
        let mut panel_orders = stored.into_order();

        use strum::IntoEnumIterator;
        for kind in PanelKind::iter() {
            if kind.position(&panel_orders).is_none() {
                let panels =
                    panel_orders.entry(kind.default_position()).or_default();
                panels.push_back(kind);
            }
        }

        Ok(panel_orders)
    }

    pub fn save_panel_orders(&self, order: PanelOrder) {
        self.save(SaveEvent::PanelOrder(order));
    }

    fn insert_panel_orders(&self, order: &PanelOrder) -> Result<()> {
        let stored = StoredPanelOrder::new(order.clone());
        let info = serde_json::to_string_pretty(&stored)?;
        std::fs::write(self.folder.join(PANEL_ORDERS), info)?;
        Ok(())
    }

    /// What the Projects panel shows.
    pub fn get_projects(&self) -> Result<ProjectsInfo> {
        let projects = std::fs::read_to_string(self.folder.join(PROJECTS))?;
        Ok(serde_json::from_str(&projects)?)
    }

    pub fn save_projects(&self, projects: ProjectsInfo) {
        self.save(SaveEvent::Projects(projects));
    }

    fn insert_projects(&self, projects: &ProjectsInfo) -> Result<()> {
        let projects = serde_json::to_string_pretty(projects)?;
        std::fs::write(self.folder.join(PROJECTS), projects)?;
        Ok(())
    }

    /// What the user did with the threads of the agent.
    pub fn get_agent_threads(&self) -> Result<AgentThreads> {
        let threads = std::fs::read_to_string(self.folder.join(AGENT_THREADS))?;
        Ok(serde_json::from_str(&threads)?)
    }

    pub fn save_agent_threads(&self, change: AgentThreadsChange) {
        self.save(SaveEvent::AgentThreads(change));
    }

    /// Reads what is stored each time: another Aigent may have changed it.
    fn change_agent_threads(&self, change: AgentThreadsChange) -> Result<()> {
        let mut threads =
            stored("the state of the agent's threads", self.get_agent_threads())
                .unwrap_or_default();
        match change {
            AgentThreadsChange::Last { cwd, thread } => {
                match thread {
                    Some(thread) => threads.last.insert(cwd, thread),
                    None => threads.last.remove(&cwd),
                };
            }
            AgentThreadsChange::Unread { id, unread } => {
                if unread {
                    threads.unread.insert(id);
                } else {
                    threads.unread.remove(&id);
                }
            }
        }
        let threads = serde_json::to_string_pretty(&threads)?;
        std::fs::write(self.folder.join(AGENT_THREADS), threads)?;
        Ok(())
    }

    pub fn save_doc_position(
        &self,
        workspace: &LapceWorkspace,
        path: PathBuf,
        cursor_offset: usize,
        scroll_offset: Vec2,
    ) {
        let info = DocInfo {
            workspace: workspace.clone(),
            path,
            scroll_offset: (scroll_offset.x, scroll_offset.y),
            cursor_offset,
        };
        self.save(SaveEvent::Doc(info));
    }

    fn insert_doc(&self, info: &DocInfo) -> Result<()> {
        let folder = self
            .workspace_folder
            .join(workspace_folder_name(&info.workspace))
            .join(WORKSPACE_FILES);
        make_folder(&folder);
        let contents = serde_json::to_string_pretty(info)?;
        std::fs::write(folder.join(doc_path_name(&info.path)), contents)?;
        Ok(())
    }

    pub fn get_doc_info(
        &self,
        workspace: &LapceWorkspace,
        path: &Path,
    ) -> Result<DocInfo> {
        let folder = self
            .workspace_folder
            .join(workspace_folder_name(workspace))
            .join(WORKSPACE_FILES);
        let info = std::fs::read_to_string(folder.join(doc_path_name(path)))?;
        let info: DocInfo = serde_json::from_str(&info)?;
        Ok(info)
    }
}

/// What `read` got of `what` is stored, or `None`, which is logged when it is there and could not
/// be read.
pub fn stored<T>(what: &str, read: Result<T>) -> Option<T> {
    match read {
        Ok(stored) => Some(stored),
        // Nothing was stored yet, as before the first save.
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|err| err.kind() == std::io::ErrorKind::NotFound) =>
        {
            None
        }
        Err(err) => {
            tracing::warn!("{what} could not be read and is not used: {err:#}");
            None
        }
    }
}

fn make_folder(folder: &Path) {
    if let Err(err) = std::fs::create_dir_all(folder) {
        tracing::warn!("the folder {folder:?} could not be made: {err}");
    }
}

fn workspace_folder_name(workspace: &LapceWorkspace) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_key_only(&workspace.to_string())
        .finish()
}

fn doc_path_name(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use app_types::{
        panel::{
            AgentColumn, LAYOUT_VERSION, PanelInfo, PanelSection, PanelSize,
            StoredPanelOrder, default_panel_order, kind::PanelKind,
            position::PanelPosition,
        },
        session::{AgentThreadsChange, LastThread},
        workspace::LapceWorkspace,
    };
    use crossbeam_channel::unbounded;

    use super::{
        LapceDb, PANEL_ORDERS, WORKSPACE_INFO, stored, workspace_folder_name,
    };

    /// A database in `folder` that saves nothing.
    fn db_in(folder: &std::path::Path) -> LapceDb {
        let (save_tx, _) = unbounded();
        LapceDb {
            folder: folder.to_path_buf(),
            workspace_folder: folder.join("workspaces"),
            save_tx,
        }
    }

    #[test]
    fn a_stored_panel_order_without_a_new_panel_gets_it_where_it_is_by_default() {
        let folder = tempfile::tempdir().unwrap();
        // As a version without the Problem panel stored it, with a panel the user moved.
        let mut stored = default_panel_order();
        for (_, panels) in stored.iter_mut() {
            panels.retain(|kind| {
                !matches!(kind, PanelKind::Problem | PanelKind::FileExplorer)
            });
        }
        stored
            .entry(PanelPosition::RightTop)
            .or_default()
            .push_front(PanelKind::FileExplorer);
        let json = serde_json::to_string(&StoredPanelOrder::new(stored)).unwrap();
        assert!(!json.contains("Problem"), "{json}");
        std::fs::write(folder.path().join(PANEL_ORDERS), json).unwrap();

        let order = db_in(folder.path()).get_panel_orders().unwrap();
        let right: Vec<PanelKind> =
            order[&PanelPosition::RightTop].iter().copied().collect();
        assert_eq!(right.first(), Some(&PanelKind::FileExplorer));
        assert_eq!(
            right.last(),
            Some(&PanelKind::Problem),
            "the new panel comes last, after what was stored"
        );
        let all: usize = order.values().map(|panels| panels.len()).sum();
        let by_default: usize = default_panel_order()
            .values()
            .map(|panels| panels.len())
            .sum();
        assert_eq!(all, by_default, "each panel is there once");
    }

    #[test]
    fn the_state_of_the_agents_threads_is_changed_one_by_one() {
        let folder = tempfile::tempdir().unwrap();
        let db = db_in(folder.path());
        let last = |id: &str| LastThread {
            id: id.to_string(),
            title: "a title".to_string(),
        };
        let shows = |cwd: &str, thread| AgentThreadsChange::Last {
            cwd: cwd.into(),
            thread,
        };
        let unread = |id: &str, unread| AgentThreadsChange::Unread {
            id: id.to_string(),
            unread,
        };
        for change in [
            shows("/one", Some(last("a"))),
            shows("/two", Some(last("b"))),
            shows("/one", Some(last("c"))),
            shows("/two", None),
            unread("a", true),
            unread("b", true),
            unread("a", false),
            unread("a", false),
        ] {
            db.change_agent_threads(change).unwrap();
        }
        let threads = db.get_agent_threads().unwrap();
        assert_eq!(threads.last, [("/one".into(), last("c"))].into());
        assert_eq!(threads.unread, ["b".to_string()].into());
    }

    /// The order of the panels as it was stored before the layout had a version: with the Agent
    /// panel, which is no panel any more.
    const ORDER_WITHOUT_VERSION: &str = r#"{
        "RightTop": ["DocumentSymbol", "Agent"],
        "BottomLeft": ["Terminal", "Search", "Problem"],
        "LeftTop": ["Debug", "FileExplorer"]
    }"#;

    #[test]
    fn a_panel_order_without_a_version_is_replaced_and_a_later_one_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let db = db_in(folder.path());
        std::fs::write(folder.path().join(PANEL_ORDERS), ORDER_WITHOUT_VERSION)
            .unwrap();
        assert_eq!(db.get_panel_orders().unwrap(), default_panel_order());

        let mut moved = default_panel_order();
        moved[&PanelPosition::RightTop].retain(|kind| *kind != PanelKind::Search);
        moved
            .entry(PanelPosition::LeftBottom)
            .or_default()
            .push_back(PanelKind::Search);
        db.insert_panel_orders(&moved).unwrap();
        assert_eq!(db.get_panel_orders().unwrap(), moved);
    }

    /// What a version before the agent's column stored for a workspace.
    fn workspace_without_a_layout_version() -> String {
        format!(
            r#"{{
                "split": {{ "direction": "Vertical", "children": [] }},
                "panel": {{
                    "panels": {ORDER_WITHOUT_VERSION},
                    "styles": {{
                        "LeftTop": {{ "active": 1, "shown": false, "maximized": false }},
                        "BottomLeft": {{ "active": 2, "shown": true, "maximized": true }},
                        "RightTop": {{ "active": 1, "shown": true, "maximized": false }}
                    }},
                    "size": {{
                        "left": 111.0, "left_split": 0.5,
                        "bottom": 222.0, "bottom_split": 0.5,
                        "right": 333.0, "right_split": 0.5
                    }},
                    "sections": {{ "FileExplorer": false, "OpenEditor": true }}
                }},
                "breakpoints": {{
                    "/w/a.rs": []
                }}
            }}"#
        )
    }

    #[test]
    fn a_workspace_without_a_layout_version_loses_its_layout_only() {
        let folder = tempfile::tempdir().unwrap();
        let db = db_in(folder.path());
        let workspace = LapceWorkspace::default();
        let place = db.workspace_folder.join(workspace_folder_name(&workspace));
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(
            place.join(WORKSPACE_INFO),
            workspace_without_a_layout_version(),
        )
        .unwrap();

        let mut info = db.get_workspace_info(&workspace).unwrap();
        let default = PanelInfo::default();
        assert_eq!(info.panel.version, LAYOUT_VERSION);
        assert_eq!(info.panel.styles, default.styles);
        assert_eq!(info.panel.size, default.size);
        assert_eq!(info.panel.agent, default.agent);
        assert_eq!(
            info.panel.sections.get(&PanelSection::FileExplorer),
            Some(&false),
            "the folded sections stay"
        );
        assert_eq!(info.breakpoints.len(), 1, "and so does the rest");

        // What the user sets after that stays.
        info.panel.size = PanelSize {
            left: 199.0,
            ..PanelSize::default()
        };
        info.panel.agent = AgentColumn {
            width: 612.0,
            shown: false,
        };
        db.insert_workspace(&workspace, &info).unwrap();
        let again = db.get_workspace_info(&workspace).unwrap();
        assert_eq!(again.panel.size, info.panel.size);
        assert_eq!(again.panel.agent, info.panel.agent);
    }

    #[test]
    fn a_panel_order_that_cannot_be_read_is_not_used() {
        let folder = tempfile::tempdir().unwrap();
        let unknown = r#"{ "version": 1, "panels": { "LeftTop": ["Unknown"] } }"#;
        std::fs::write(folder.path().join(PANEL_ORDERS), unknown).unwrap();
        let order = db_in(folder.path()).get_panel_orders();
        assert!(stored("the order of the panels", order).is_none());
    }

    #[test]
    fn the_default_panel_order_has_each_panel_once_where_it_is_by_default() {
        use strum::IntoEnumIterator;
        let order = default_panel_order();
        for kind in PanelKind::iter() {
            let places: Vec<_> = order
                .iter()
                .filter(|(_, panels)| panels.contains(&kind))
                .map(|(position, _)| *position)
                .collect();
            assert_eq!(places, [kind.default_position()], "{kind:?}");
        }
    }
}
