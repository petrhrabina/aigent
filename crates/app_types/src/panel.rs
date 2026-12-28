pub mod kind;
pub mod position;
pub mod style;

use std::collections::HashMap;

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{IntoDeserializer, value},
};

use self::{kind::PanelKind, position::PanelPosition, style::PanelStyle};

/// The version of the window's layout. What is stored with a lower one, or with none, was made for
/// another layout: it is replaced by the default once, see [`PanelInfo::migrated`] and
/// [`StoredPanelOrder::into_order`]. Raise it when the default layout changes.
///
/// Version 1 gave the agent a column of its own.
pub const LAYOUT_VERSION: u32 = 1;

pub type PanelOrder = im::HashMap<PanelPosition, im::Vector<PanelKind>>;

pub fn default_panel_order() -> PanelOrder {
    let mut order = PanelOrder::new();
    order.insert(
        PanelPosition::LeftTop,
        im::vector![PanelKind::FileExplorer, PanelKind::Pages],
    );
    order.insert(PanelPosition::BottomLeft, im::vector![PanelKind::Terminal]);
    order.insert(
        PanelPosition::RightTop,
        im::vector![
            PanelKind::SourceControl,
            PanelKind::Search,
            PanelKind::Problem,
            PanelKind::DocumentSymbol,
            PanelKind::CallHierarchy,
            PanelKind::References,
            PanelKind::Implementation,
            PanelKind::Plugin,
            PanelKind::Debug,
            PanelKind::Workflows,
        ],
    );

    order
}

/// The order of the panels as it is stored, which all workspaces share.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredPanelOrder {
    /// The [`LAYOUT_VERSION`] it was stored by. Before there was one the file was the order
    /// itself, whose keys are read as unknown fields here.
    #[serde(default)]
    version: u32,
    #[serde(default)]
    panels: PanelOrder,
}

impl StoredPanelOrder {
    pub fn new(panels: PanelOrder) -> Self {
        Self {
            version: LAYOUT_VERSION,
            panels,
        }
    }

    /// The stored order, or the default for one of an older layout.
    pub fn into_order(self) -> PanelOrder {
        if self.version < LAYOUT_VERSION {
            default_panel_order()
        } else {
            self.panels
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Hash, PartialEq, Eq)]
pub enum PanelSection {
    FileExplorer,
    Error,
    Warn,
    Changes,
    Installed,
    Available,
    Process,
    Variable,
    StackFrame,
    Breakpoint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelSize {
    pub left: f64,
    pub left_split: f64,
    pub bottom: f64,
    pub bottom_split: f64,
    pub right: f64,
    pub right_split: f64,
}

impl Default for PanelSize {
    fn default() -> Self {
        Self {
            left: 250.0,
            left_split: 0.5,
            bottom: 300.0,
            bottom_split: 0.5,
            // The buttons of the panels that are there by default are in one row.
            right: 350.0,
            right_split: 0.5,
        }
    }
}

/// The agent's column, between the left panels and the centre.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentColumn {
    /// The width the user gave it. It is shown narrower in a window without the space.
    pub width: f64,
    pub shown: bool,
}

impl Default for AgentColumn {
    fn default() -> Self {
        Self {
            width: 480.0,
            shown: true,
        }
    }
}

/// The layout of a workspace's window as it is stored.
#[derive(Clone, Serialize, Deserialize)]
pub struct PanelInfo {
    /// The [`LAYOUT_VERSION`] it was stored by, 0 before there was one.
    #[serde(default)]
    pub version: u32,
    pub styles: im::HashMap<PanelPosition, PanelStyle>,
    pub size: PanelSize,
    #[serde(default)]
    pub agent: AgentColumn,
    #[serde(deserialize_with = "known_sections")]
    pub sections: im::HashMap<PanelSection, bool>,
}

/// Reads which sections are unfolded, without those there are no more, as Open Editors.
fn known_sections<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<im::HashMap<PanelSection, bool>, D::Error> {
    let stored = HashMap::<String, bool>::deserialize(deserializer)?;
    let known = stored.into_iter().filter_map(|(name, open)| {
        let name: value::StringDeserializer<value::Error> = name.into_deserializer();
        Some((PanelSection::deserialize(name).ok()?, open))
    });
    Ok(known.collect())
}

impl Default for PanelInfo {
    fn default() -> Self {
        let style = |shown| PanelStyle {
            active: 0,
            shown,
            maximized: false,
        };
        Self {
            version: LAYOUT_VERSION,
            styles: im::hashmap! {
                PanelPosition::LeftTop => style(true),
                PanelPosition::LeftBottom => style(false),
                PanelPosition::BottomLeft => style(true),
                PanelPosition::BottomRight => style(false),
                PanelPosition::RightTop => style(false),
                PanelPosition::RightBottom => style(false)
            },
            size: PanelSize::default(),
            agent: AgentColumn::default(),
            sections: im::HashMap::new(),
        }
    }
}

impl PanelInfo {
    /// One of an older layout becomes the default, with the sections folded as they were.
    pub fn migrated(self) -> Self {
        if self.version < LAYOUT_VERSION {
            Self {
                sections: self.sections,
                ..Self::default()
            }
        } else {
            self
        }
    }
}
