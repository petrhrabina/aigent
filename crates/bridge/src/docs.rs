//! The service `docs`: the pages of a workspace, made from their MDX sources.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::method::methods;

methods! {
    "docs/pages": Pages => PageList,
    "docs/render": Render => Rendered,
    "docs/build": Build => Built,
}

/// Asks for the list of pages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pages {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageList {
    pub pages: Vec<PageInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageInfo {
    pub route: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub source: PathBuf,
    /// The route of the source, when one source makes more pages: `/tasks/[key]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

/// Asks for one page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Render {
    pub route: String,
    pub audience: Audience,
}

/// Who a page is for. Each sees a part the other does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Audience {
    Humans,
    Agents,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rendered {
    pub page: Page,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub route: String,
    pub title: String,
    pub source: PathBuf,
    pub frontmatter: Map<String, Value>,
    /// Empty when the page cannot be built; `problems` says why.
    pub blocks: Vec<Block>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub source: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub message: String,
}

/// A piece of a page. The texts are Markdown, inline in cells and items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Block {
    Markdown {
        text: String,
    },
    Table {
        columns: Vec<Column>,
        #[serde(skip_serializing_if = "Option::is_none")]
        header: Option<Vec<Cell>>,
        rows: Vec<Vec<Cell>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        footer: Option<Vec<Cell>>,
    },
    List {
        ordered: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        start: Option<u64>,
        items: Vec<Item>,
    },
    Tree {
        root: Node,
    },
    Details {
        summary: String,
        open: bool,
        blocks: Vec<Block>,
    },
    Chart {
        kind: ChartKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        labels: Vec<String>,
        series: Vec<Series>,
    },
    /// A button that sends a request to the bridge.
    Action {
        label: String,
        method: String,
        params: Map<String, Value>,
        /// The question to ask first.
        #[serde(skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
    },
    /// A block of a type this version does not know, or not in this shape, as it was sent.
    #[serde(untagged)]
    Unknown(Value),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col_span: Option<u32>,
    /// Instead of the alignment of the column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Block>>,
}

/// A file, or a folder when it has `children`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<Node>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartKind {
    Bar,
    Line,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    /// One for each label.
    pub values: Vec<f64>,
}

/// Writes all pages for agents to `docs/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Build {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Built {
    /// The number of files.
    pub written: u32,
    pub problems: Vec<Problem>,
}

/// Pages have a different result now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
    pub routes: Vec<String>,
    /// So has the list of pages.
    pub pages_changed: bool,
}
