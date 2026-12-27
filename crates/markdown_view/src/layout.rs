//! Pure layout decisions: list markers, table shape, image formats and the
//! mapping between source lines and vertical offsets.

use markdown::{Alignment, BlockKind, List, Table, TableCell};

/// What is shown in front of a list item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    /// A bullet; the glyph depends on the nesting depth of the list.
    Bullet {
        /// Nesting depth of the list, 0 for a top-level list.
        depth: usize,
    },
    /// The number of an item of an ordered list.
    Number(u64),
    /// A task checkbox, checked or not.
    Task(bool),
}

impl ListMarker {
    /// The text of the marker. Task markers are drawn as a box, their text
    /// is only used for accessibility and copying.
    pub fn text(&self) -> String {
        match self {
            ListMarker::Bullet { depth } => match depth % 3 {
                0 => "\u{2022}".to_string(),
                1 => "\u{25E6}".to_string(),
                _ => "\u{25AA}".to_string(),
            },
            ListMarker::Number(number) => format!("{number}."),
            ListMarker::Task(true) => "[x]".to_string(),
            ListMarker::Task(false) => "[ ]".to_string(),
        }
    }
}

/// The marker of every item of `list`, which is nested `depth` lists deep.
///
/// Ordered lists count from their start number. A task item shows its
/// checkbox instead of the bullet or number, but still takes its number.
pub fn list_markers(list: &List, depth: usize) -> Vec<ListMarker> {
    list.items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let task = match &item.kind {
                BlockKind::ListItem(item) => item.task,
                _ => None,
            };
            match (task, list.start) {
                (Some(checked), _) => ListMarker::Task(checked),
                (None, Some(start)) => {
                    ListMarker::Number(start.saturating_add(index as u64))
                }
                (None, None) => ListMarker::Bullet { depth },
            }
        })
        .collect()
}

/// The shape of a table as it is laid out in a grid.
#[derive(Debug, Clone, PartialEq)]
pub struct TableGrid<'a> {
    /// Alignment of each column; its length is the column count.
    pub alignments: Vec<Alignment>,
    /// The header cells, one per column; `None` for a missing cell.
    pub header: Vec<Option<&'a TableCell>>,
    /// The body rows, each with one entry per column.
    pub rows: Vec<Vec<Option<&'a TableCell>>>,
}

impl TableGrid<'_> {
    /// Number of columns.
    pub fn columns(&self) -> usize {
        self.alignments.len()
    }
}

/// Decides the grid of a table.
///
/// The column count is that of the delimiter row (falling back to the header
/// when the table has no alignments). Every row is brought to that count:
/// missing cells are empty, surplus cells are dropped, as GFM specifies.
pub fn table_grid(table: &Table) -> TableGrid<'_> {
    let columns = if table.alignments.is_empty() {
        table.header.cells.len()
    } else {
        table.alignments.len()
    };
    let mut alignments = table.alignments.clone();
    alignments.resize(columns, Alignment::None);
    fn normalize(cells: &[TableCell], columns: usize) -> Vec<Option<&TableCell>> {
        (0..columns).map(|column| cells.get(column)).collect()
    }
    TableGrid {
        alignments,
        header: normalize(&table.header.cells, columns),
        rows: table
            .rows
            .iter()
            .map(|row| normalize(&row.cells, columns))
            .collect(),
    }
}

/// The format of image data, as far as the views care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// An SVG document, shown by the vector view.
    Svg,
    /// A raster image, shown by the image view.
    Raster,
}

/// Tells SVG from raster images by content.
pub fn sniff_image_format(bytes: &[u8]) -> ImageFormat {
    let head = &bytes[..bytes.len().min(1024)];
    let head = String::from_utf8_lossy(head);
    let head = head.trim_start_matches('\u{FEFF}').trim_start();
    if head.starts_with("<svg")
        || (head.starts_with("<?xml") || head.starts_with("<!"))
            && head.contains("<svg")
    {
        ImageFormat::Svg
    } else {
        ImageFormat::Raster
    }
}

/// The size at which something of natural size `natural` is shown in
/// `available` width: scaled down to fit, never scaled up.
pub fn fit_width(natural: (f32, f32), available: f32) -> (f32, f32) {
    let (width, height) = natural;
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return (0.0, 0.0);
    }
    if available.is_finite() && available >= 0.0 && available < width {
        (available, available * height / width)
    } else {
        (width, height)
    }
}

/// The vertical extent of a top-level block and the source lines it covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockExtent {
    /// First source line of the block (0-based).
    pub start_line: usize,
    /// Last source line of the block (inclusive).
    pub end_line: usize,
    /// Top of the block in the content.
    pub top: f64,
    /// Bottom of the block in the content.
    pub bottom: f64,
}

/// The vertical offset in the content at which source line `line` is shown.
///
/// `extents` are the top-level blocks in document order. Inside a block the
/// offset is interpolated over its lines; a line between two blocks maps to
/// the end of the block before it, a line before the first block to its top.
pub fn offset_of_line(extents: &[BlockExtent], line: usize) -> Option<f64> {
    let index = extents
        .partition_point(|extent| extent.start_line <= line)
        .checked_sub(1);
    let Some(index) = index else {
        return extents.first().map(|extent| extent.top);
    };
    let extent = extents.get(index)?;
    if line > extent.end_line {
        return Some(extent.bottom);
    }
    let lines = (extent.end_line - extent.start_line + 1) as f64;
    let fraction = (line - extent.start_line) as f64 / lines;
    Some(extent.top + fraction * (extent.bottom - extent.top))
}

/// The source line shown at vertical offset `offset` of the content: the
/// inverse of [`offset_of_line`].
pub fn line_at_offset(extents: &[BlockExtent], offset: f64) -> Option<usize> {
    let index = extents.partition_point(|extent| extent.bottom <= offset);
    let Some(extent) = extents.get(index) else {
        return extents.last().map(|extent| extent.end_line);
    };
    if offset <= extent.top {
        return Some(extent.start_line);
    }
    let height = extent.bottom - extent.top;
    if height <= 0.0 {
        return Some(extent.start_line);
    }
    let lines = extent.end_line - extent.start_line + 1;
    let fraction = (offset - extent.top) / height;
    let line = (fraction * lines as f64).floor() as usize;
    Some(extent.start_line + line.min(lines - 1))
}
