//! A table of a page, by the table of the kit, which draws only the rows that are seen.

use domain::Rows;
use gpui_kit::component::{
    Sizable, Size,
    table::{Column, DataTable, TableDelegate, TableState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement,
    SharedString, Styled, Window, div, px,
};
use ui::message;

use crate::rows::{one_line, rest};

/// The table scrolls by itself when it has more rows.
const SEEN_ROWS: usize = 15;
/// By so many rows the width of a column is guessed.
const MEASURED_ROWS: usize = 100;
/// About the width of a letter in the font of a table.
const LETTER: f32 = 7.5;

/// A count of rows or letters, for drawing. Those over the limit are cut off anyway.
fn small(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

pub(crate) struct TableView(Entity<TableState<Delegate>>);

struct Delegate {
    rows: Rows,
    columns: Vec<Column>,
    /// The column that takes the width which the others leave, the last one with text.
    wide: Option<usize>,
}

impl TableView {
    pub(crate) fn new(rows: &Rows, window: &mut Window, cx: &mut App) -> Self {
        let delegate = Delegate::new(rows.clone());
        Self(cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .col_movable(false)
                .col_selectable(false)
                .sortable(false)
        }))
    }

    pub(crate) fn rows<'a>(&self, cx: &'a App) -> &'a Rows {
        &self.0.read(cx).delegate().rows
    }

    pub(crate) fn set_rows(&self, rows: &Rows, cx: &mut App) {
        self.0.update(cx, |state, cx| {
            let has_same_columns = state.delegate().rows.columns == rows.columns;
            let old =
                std::mem::replace(state.delegate_mut(), Delegate::new(rows.clone()));
            if has_same_columns {
                // The widths stay, also those that the user has set.
                state.delegate_mut().columns = old.columns;
                state.delegate_mut().wide = old.wide;
                cx.notify();
            } else {
                state.refresh(cx);
            }
        });
    }

    pub(crate) fn draw(&self, cx: &App) -> AnyElement {
        let rows = self.rows(cx);
        if rows.rows.is_empty() {
            return message("No rows", cx);
        }
        let row = Size::Small.table_row_height();
        // With the header and the border.
        let height = row * small(rows.rows.len().min(SEEN_ROWS) + 1) + px(2.);
        v_flex()
            .w_full()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .h(height)
                    .child(DataTable::new(&self.0).small()),
            )
            .children(rest(rows, cx))
            .into_any_element()
    }
}

impl Delegate {
    fn new(rows: Rows) -> Self {
        let columns = (0..rows.columns.len())
            .map(|at| column(&rows, at))
            .collect();
        let wide = (0..rows.columns.len()).rfind(|at| !rows.is_number(*at));
        Self {
            rows,
            columns,
            wide,
        }
    }
}

fn column(rows: &Rows, at: usize) -> Column {
    let name = &rows.columns[at];
    let letters = rows
        .rows
        .iter()
        .take(MEASURED_ROWS)
        .map(|row| one_line(&row[at]).chars().count())
        .chain([name.chars().count()])
        .max()
        .unwrap_or_default();
    let width = (small(letters) * LETTER + 24.).clamp(56., 420.);
    // Two columns can have one name.
    let column = Column::new(at.to_string(), name.clone())
        .width(px(width))
        .min_width(px(width.min(120.)));
    if rows.is_number(at) {
        column.text_right()
    } else {
        column
    }
}

impl TableDelegate for Delegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.rows.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        self.columns[column].clone()
    }

    fn fill_column(&self, column: usize, _: &App) -> bool {
        self.wide == Some(column)
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .w_full()
            .truncate()
            .child(one_line(&self.rows.rows[row][column]))
    }

    fn cell_label(
        &self,
        row: usize,
        column: usize,
        _: &App,
    ) -> Option<SharedString> {
        Some(one_line(&self.rows.rows[row][column]))
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.rows.rows[row][column].to_string()
    }
}
