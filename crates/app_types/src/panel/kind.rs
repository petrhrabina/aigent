use serde::{Deserialize, Serialize};
use strum_macros::EnumIter;

use super::{PanelOrder, position::PanelPosition};
use crate::icon::LapceIcons;

#[derive(
    Clone, Copy, PartialEq, Serialize, Deserialize, Hash, Eq, Debug, EnumIter,
)]
pub enum PanelKind {
    Terminal,
    FileExplorer,
    SourceControl,
    Plugin,
    Search,
    Problem,
    Debug,
    CallHierarchy,
    DocumentSymbol,
    References,
    Implementation,
    Pages,
    Workflows,
}

impl PanelKind {
    /// The panel's name, as its switcher button shows it.
    pub fn title(&self) -> &'static str {
        match self {
            PanelKind::Terminal => "Terminal",
            PanelKind::FileExplorer => "File Explorer",
            PanelKind::SourceControl => "Source Control",
            PanelKind::Plugin => "Plugins",
            PanelKind::Search => "Search",
            PanelKind::Problem => "Problems",
            PanelKind::Debug => "Debug",
            PanelKind::CallHierarchy => "Call Hierarchy",
            PanelKind::DocumentSymbol => "Document Symbol",
            PanelKind::References => "References",
            PanelKind::Implementation => "Implementation",
            PanelKind::Pages => "Pages",
            PanelKind::Workflows => "Workflows",
        }
    }

    pub fn svg_name(&self) -> &'static str {
        match &self {
            PanelKind::Terminal => LapceIcons::TERMINAL,
            PanelKind::FileExplorer => LapceIcons::FILE_EXPLORER,
            PanelKind::SourceControl => LapceIcons::SCM,
            PanelKind::Plugin => LapceIcons::EXTENSIONS,
            PanelKind::Search => LapceIcons::SEARCH,
            PanelKind::Problem => LapceIcons::PROBLEM,
            PanelKind::Debug => LapceIcons::DEBUG,
            PanelKind::CallHierarchy => LapceIcons::TYPE_HIERARCHY,
            PanelKind::DocumentSymbol => LapceIcons::DOCUMENT_SYMBOL,
            PanelKind::References => LapceIcons::REFERENCES,
            PanelKind::Implementation => LapceIcons::IMPLEMENTATION,
            PanelKind::Pages => LapceIcons::OPEN_PREVIEW,
            PanelKind::Workflows => LapceIcons::WORKFLOWS,
        }
    }

    pub fn position(&self, order: &PanelOrder) -> Option<(usize, PanelPosition)> {
        for (pos, panels) in order.iter() {
            let index = panels.iter().position(|k| k == self);
            if let Some(index) = index {
                return Some((index, *pos));
            }
        }
        None
    }

    /// Where the panel is until the user moves it: the files and the pages on
    /// the left, the terminal under the centre and the rest on the right.
    pub fn default_position(&self) -> PanelPosition {
        match self {
            PanelKind::FileExplorer | PanelKind::Pages => PanelPosition::LeftTop,
            PanelKind::Terminal => PanelPosition::BottomLeft,
            PanelKind::SourceControl
            | PanelKind::Plugin
            | PanelKind::Search
            | PanelKind::Problem
            | PanelKind::Debug
            | PanelKind::CallHierarchy
            | PanelKind::DocumentSymbol
            | PanelKind::References
            | PanelKind::Implementation
            | PanelKind::Workflows => PanelPosition::RightTop,
        }
    }
}
