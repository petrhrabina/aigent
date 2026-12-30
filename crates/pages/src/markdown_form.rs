//! A page as Markdown, the form that an agent gets.

use domain::{Cell, PageBlock, PageContent, PageProblem, Rows};

use crate::escape::escape;

/// An agent pays for each row by its attention, so it gets only the first of them.
const ROWS: usize = 200;

/// The page as Markdown. What is hidden behind a title in the window is here as any other text.
#[must_use]
pub fn markdown(page: &PageContent) -> String {
    let mut written = vec![format!("# {}", escape(&page.title))];
    write_blocks(&page.blocks, 2, &mut written);
    written.join("\n\n") + "\n"
}

fn write_blocks(blocks: &[PageBlock], level: usize, written: &mut Vec<String>) {
    for block in blocks {
        match block {
            PageBlock::Text(text) => written.push(text.trim_end().to_string()),
            PageBlock::Section { title, blocks }
            | PageBlock::Details { title, blocks, .. } => {
                let marks = "#".repeat(level);
                written.push(format!("{marks} {}", escape(title)));
                write_blocks(blocks, (level + 1).min(6), written);
            }
            PageBlock::Table(rows) if rows.rows.is_empty() => {
                written.push("_No rows_".to_string());
            }
            PageBlock::Table(rows) => {
                written.push(table(rows));
                written.extend(rest(rows));
            }
            PageBlock::List { rows, .. } if rows.rows.is_empty() => {
                written.push("_No items_".to_string());
            }
            PageBlock::List { rows, is_ordered } => {
                written.push(list(rows, *is_ordered));
                written.extend(rest(rows));
            }
            PageBlock::Problem(problem) => written.push(problem_text(problem)),
        }
    }
}

fn table(rows: &Rows) -> String {
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let names = rows.columns.iter().map(|it| escape(it)).collect();
    let marks = (0..rows.columns.len())
        .map(|column| {
            if rows.is_number(column) {
                "---:"
            } else {
                "---"
            }
        })
        .map(str::to_string)
        .collect();
    let mut lines = vec![line(names), line(marks)];
    for row in rows.rows.iter().take(ROWS) {
        lines.push(line(row.iter().map(|it| escape(&it.to_string())).collect()));
    }
    lines.join("\n")
}

fn list(rows: &Rows, is_ordered: bool) -> String {
    let items = rows.rows.iter().take(ROWS).enumerate();
    let lines: Vec<_> = items
        .map(|(index, row)| {
            let mark = if is_ordered {
                format!("{}.", index + 1)
            } else {
                "-".to_string()
            };
            let cells: Vec<_> = row
                .iter()
                .filter(|it| **it != Cell::Null)
                .map(|it| escape(&it.to_string()))
                .collect();
            format!("{mark} {}", cells.join(" · "))
        })
        .collect();
    lines.join("\n")
}

/// Says that the rows above are not all.
fn rest(rows: &Rows) -> Option<String> {
    let shown = rows.rows.len().min(ROWS);
    let known = rows.rows.len();
    let of = match (rows.has_more, known > shown) {
        (true, _) => format!("more than {known}"),
        (false, true) => known.to_string(),
        (false, false) => return None,
    };
    Some(format!("_These are the first {shown} rows of {of}._"))
}

fn problem_text(problem: &PageProblem) -> String {
    let PageProblem {
        line,
        message,
        query,
    } = problem;
    let mut text = format!("**Line {line} of the template:** {}", escape(message));
    if let Some(query) = query {
        let longest = query.split(|it| it != '`').map(str::len).max();
        let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
        text = format!("{text}\n\n{fence}sql\n{query}\n{fence}");
    }
    text
}
