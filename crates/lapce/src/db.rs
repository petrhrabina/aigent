use std::rc::Rc;

pub use ::db::*;
use anyhow::Result;
use floem::reactive::SignalGet;

use crate::{
    app::{AppData, AppInfo},
    window::WindowData,
    window_tab::WindowTabData,
};

/// Stores the live data of the app, of a window and of a window tab.
pub trait LapceDbExt {
    fn save_window_tab(&self, data: Rc<WindowTabData>) -> Result<()>;

    fn save_app(&self, data: &AppData) -> Result<()>;

    fn insert_app(&self, data: AppData) -> Result<()>;

    fn save_window(&self, data: WindowData) -> Result<()>;

    fn insert_window(&self, data: WindowData) -> Result<()>;

    fn insert_window_tab(&self, data: Rc<WindowTabData>) -> Result<()>;
}

impl LapceDbExt for LapceDb {
    fn save_window_tab(&self, data: Rc<WindowTabData>) -> Result<()> {
        let workspace = (*data.workspace).clone();
        let workspace_info = data.workspace_info();

        self.save_tx
            .send(SaveEvent::Workspace(workspace, workspace_info))?;
        // self.insert_unsaved_buffer(main_split)?;

        Ok(())
    }

    fn save_app(&self, data: &AppData) -> Result<()> {
        let windows = data.windows.get_untracked();
        for (_, window) in &windows {
            if let Err(err) = self.save_window(window.clone()) {
                tracing::error!("a window is not saved: {err:#}");
            }
        }

        let info = AppInfo {
            windows: windows
                .iter()
                .map(|(_, window_data)| window_data.info())
                .collect(),
        };
        if info.windows.is_empty() {
            return Ok(());
        }

        self.save_tx.send(SaveEvent::App(info))?;

        Ok(())
    }

    fn insert_app(&self, data: AppData) -> Result<()> {
        let windows = data.windows.get_untracked();
        if windows.is_empty() {
            // insert_app is called after window is closed, so we don't want to store it
            return Ok(());
        }
        for (_, window) in &windows {
            if let Err(err) = self.insert_window(window.clone()) {
                tracing::warn!("a window could not be saved: {err:#}");
            }
        }
        let info = AppInfo {
            windows: windows
                .iter()
                .map(|(_, window_data)| window_data.info())
                .collect(),
        };
        self.insert_app_info(info)?;
        Ok(())
    }

    fn save_window(&self, data: WindowData) -> Result<()> {
        for (_, window_tab) in data.window_tabs.get_untracked().into_iter() {
            if let Err(err) = self.save_window_tab(window_tab) {
                tracing::error!("the state of a workspace is not saved: {err:#}");
            }
        }
        Ok(())
    }

    fn insert_window(&self, data: WindowData) -> Result<()> {
        for (_, window_tab) in data.window_tabs.get_untracked().into_iter() {
            if let Err(err) = self.insert_window_tab(window_tab) {
                tracing::warn!(
                    "the state of a workspace could not be saved: {err:#}"
                );
            }
        }
        let info = data.info();
        let info = serde_json::to_string_pretty(&info)?;
        std::fs::write(self.folder.join(WINDOW), info)?;
        Ok(())
    }

    fn insert_window_tab(&self, data: Rc<WindowTabData>) -> Result<()> {
        let workspace = (*data.workspace).clone();
        let workspace_info = data.workspace_info();

        self.insert_workspace(&workspace, &workspace_info)?;
        // self.insert_unsaved_buffer(main_split)?;

        Ok(())
    }
}
