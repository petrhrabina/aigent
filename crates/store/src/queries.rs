//! The queries of templates. They come from the user or from Claude, so SQLite itself holds them to
//! what a page may do: the connection cannot write, an authorizer says what a query may touch, a
//! handler stops one that takes long, and the text of the SQL is never judged here.

use std::{
    collections::BTreeSet,
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use domain::{BackendError, ProjectId, Result};
use rusqlite::{
    Connection, ErrorCode, Statement,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};

use crate::{database::Store, records::Owner};

/// Then a query is stopped.
const TIME_LIMIT: Duration = Duration::from_secs(2);
/// After how many instructions of SQLite the time is looked at. They take about 0.1 ms.
const STEPS_BETWEEN_LOOKS: i32 = 10_000;
/// The rows of a query have at most about this many bytes, the rest is not read.
const SIZE_LIMIT: usize = 16 * 1024 * 1024;

/// The columns of tables that the views read. A page can read them through a view only, but that is
/// not what keeps the rest private: a `WITH` can give itself the name of a view. What is not here,
/// such as the drafts of messages, no query can read.
const OPEN_COLUMNS: [(&str, &[&str]); 6] = [
    ("record", &["kind", "workspace", "project", "key", "data"]),
    ("workspace", &["id", "name", "cwd", "position"]),
    ("project", &["id", "cwd", "name", "description", "archived"]),
    (
        "thread_meta",
        &["conversation", "workspace", "project", "cwd", "unread"],
    ),
    (
        "run",
        &[
            "id",
            "workflow",
            "workspace",
            "project",
            "name",
            "state",
            "started",
            "ended",
        ],
    ),
    ("run_step", &["run", "cost_usd"]),
];

/// The tables with the names of all others, which `sqlite_schema` itself does not list.
const SCHEMA_TABLES: [&str; 4] = [
    "sqlite_master",
    "sqlite_schema",
    "sqlite_temp_master",
    "sqlite_temp_schema",
];

/// Tables that are functions of SQLite and read only what they are given.
const TABLE_FUNCTIONS: [&str; 2] = ["json_each", "json_tree"];

/// They would reach out of the database, or change the connection.
const FORBIDDEN_FUNCTIONS: [&str; 2] = ["load_extension", "fts3_tokenizer"];

/// Queries for one page: all of them see the same state of the database.
///
/// A query is one `SELECT`, also with a `WITH`. It reads views: one for each kind of records,
/// `workspaces`, `projects`, `threads` and `runs`. The parameter `:workspace` is the workspace the page is drawn for and
/// `:project` its project.
pub struct Queries {
    connection: Connection,
    owner: Owner,
    known: Arc<Known>,
    seen: Arc<Mutex<Seen>>,
}

/// The names in the database.
struct Known {
    views: BTreeSet<String>,
    /// Those of SQLite itself too.
    tables: BTreeSet<String>,
}

/// What the authorizer has noticed of a query.
#[derive(Default)]
struct Seen {
    views: BTreeSet<String>,
    /// Why the query was refused.
    refused: Option<String>,
}

/// The rows of a query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// The query has more rows than were asked for, or than fit in the memory for them.
    pub has_more: bool,
}

impl Rows {
    /// Whether the column has only numbers, and at least one.
    pub fn is_number(&self, column: usize) -> bool {
        let mut cells = self
            .rows
            .iter()
            .filter_map(|row| row.get(column))
            .filter(|cell| **cell != Cell::Null)
            .peekable();
        cells.peek().is_some()
            && cells.all(|cell| matches!(cell, Cell::Integer(_) | Cell::Real(_)))
    }
}

/// A value as SQLite knows it. Written out, it is what a page shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
}

impl fmt::Display for Cell {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => Ok(()),
            Self::Integer(number) => write!(formatter, "{number}"),
            Self::Real(number) => write_real(*number, formatter),
            Self::Text(text) => formatter.write_str(text),
        }
    }
}

/// With 15 digits, as SQLite itself writes it: 0.1 + 0.2 is 0.3.
fn write_real(number: f64, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let rounded: f64 = format!("{number:.14e}").parse().unwrap_or(number);
    let size = rounded.abs();
    if size == 0.0 {
        formatter.write_str("0")
    } else if !size.is_finite() || (1e-5..1e15).contains(&size) {
        write!(formatter, "{rounded}")
    } else {
        write!(formatter, "{rounded:e}")
    }
}

/// Why a query gave no rows, in words for who wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryError(String);

impl fmt::Display for QueryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for QueryError {}

impl Store {
    /// Opens the database for the queries of a page of `owner`.
    pub fn queries(&self, owner: Owner) -> Result<Queries> {
        self.connect_to_read()
            .and_then(|connection| Queries::over(connection, owner))
            .map_err(|cause| {
                BackendError::failed("The database could not be read", cause)
            })
    }
}

impl Queries {
    fn over(mut connection: Connection, owner: Owner) -> rusqlite::Result<Self> {
        // The state of the database is that of the first read, until the connection closes.
        connection.execute_batch("BEGIN")?;
        let names = |kind| -> rusqlite::Result<BTreeSet<String>> {
            connection
                .prepare("SELECT name FROM sqlite_schema WHERE type = ?1")?
                .query_map([kind], |row| row.get(0))?
                .collect()
        };
        let mut known = Known {
            views: names("view")?,
            tables: names("table")?,
        };
        known.tables.extend(SCHEMA_TABLES.map(str::to_string));
        let known = Arc::new(known);

        // One instruction can work with a whole text and is not stopped in the middle of it.
        for (limit, value) in [
            (Limit::SQLITE_LIMIT_LENGTH, SIZE_LIMIT as i32),
            (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 1000),
            (Limit::SQLITE_LIMIT_ATTACHED, 0),
        ] {
            connection.set_limit(limit, value)?;
        }
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (names, noticed) = (known.clone(), seen.clone());
        connection.authorizer(Some(move |context: AuthContext<'_>| {
            authorize(&context, &names, &mut lock(&noticed))
        }))?;
        Ok(Self {
            connection,
            owner,
            known,
            seen,
        })
    }

    /// The names of the views that queries can read.
    pub fn views(&self) -> impl Iterator<Item = &str> {
        self.known.views.iter().map(String::as_str)
    }

    /// The views that the queries have read so far. One that ended with an error may have named none,
    /// so it is worth another try after any change.
    pub fn read_views(&self) -> BTreeSet<String> {
        lock(&self.seen).views.clone()
    }

    /// Runs the query and reads at most `limit` of its rows.
    pub fn rows(
        &mut self,
        sql: &str,
        limit: usize,
    ) -> std::result::Result<Rows, QueryError> {
        self.start()?;
        self.read(sql, limit)
            .map_err(|error| self.explained(sql, error))
    }

    /// Whether the query gives something to show: a row, and when `is_value`, its first column has to
    /// be something. A sum of nothing is a row with a NULL.
    pub fn has_rows(
        &mut self,
        sql: &str,
        is_value: bool,
    ) -> std::result::Result<bool, QueryError> {
        self.start()?;
        self.look(sql, is_value)
            .map_err(|error| self.explained(sql, error))
    }

    /// Gives the next query its time.
    fn start(&mut self) -> std::result::Result<(), QueryError> {
        lock(&self.seen).refused = None;
        let end = Instant::now() + TIME_LIMIT;
        self.connection
            .progress_handler(
                STEPS_BETWEEN_LOOKS,
                Some(move || Instant::now() > end),
            )
            .map_err(|error| QueryError(error.to_string()))
    }

    fn read(&self, sql: &str, limit: usize) -> rusqlite::Result<Rows> {
        let mut statement = self.prepare(sql)?;
        let columns: Vec<_> = statement.column_names().map(str::to_string).collect();
        let count = columns.len();
        let mut read = Rows {
            columns,
            ..Rows::default()
        };
        let mut size = 0;
        let mut rows = statement.raw_query();
        while let Some(row) = rows.next()? {
            if read.rows.len() == limit || size > SIZE_LIMIT {
                read.has_more = true;
                break;
            }
            let mut cells = Vec::with_capacity(count);
            for column in 0..count {
                let cell = cell(row.get_ref(column)?);
                if let Cell::Text(text) = &cell {
                    size += text.len();
                }
                cells.push(cell);
            }
            read.rows.push(cells);
        }
        Ok(read)
    }

    fn look(&self, sql: &str, is_value: bool) -> rusqlite::Result<bool> {
        let mut statement = self.prepare(sql)?;
        if !is_value {
            // SQLite does not sort what is only asked for its existence. The query is good by itself,
            // so it ends inside the brackets, if not by a semicolon.
            let exists = format!("SELECT EXISTS (\n{sql}\n)");
            if let Ok(mut statement) = self.prepare(&exists) {
                let mut rows = statement.raw_query();
                return match rows.next()? {
                    Some(row) => row.get(0),
                    None => Ok(false),
                };
            }
            lock(&self.seen).refused = None;
        }
        let mut rows = statement.raw_query();
        match rows.next()? {
            Some(row) => Ok(!is_value || row.get_ref(0)? != ValueRef::Null),
            None => Ok(false),
        }
    }

    fn prepare(&self, sql: &str) -> rusqlite::Result<Statement<'_>> {
        let mut statement = self.connection.prepare(sql)?;
        let refuse = |reason: String| {
            lock(&self.seen).refused = Some(reason);
            Err(rusqlite::Error::InvalidQuery)
        };
        if !statement.readonly()
            || statement.is_explain() != 0
            || statement.column_count() == 0
        {
            return refuse(ONLY_SELECT.to_string());
        }
        for index in 1..=statement.parameter_count() {
            let name = statement.parameter_name(index).map(str::to_string);
            let value = match name.as_deref() {
                Some(":workspace") => self.owner.workspace.as_str(),
                Some(":project") => {
                    match self.owner.project.as_ref().map(ProjectId::as_str) {
                        Some(project) => project,
                        None => {
                            return refuse(
                                "the page is of a workspace, only a page of a project has \
                                 :project"
                                    .to_string(),
                            );
                        }
                    }
                }
                other => {
                    return refuse(format!(
                        "there is no parameter {}, only :workspace and :project",
                        other.unwrap_or("?")
                    ));
                }
            };
            statement.raw_bind_parameter(index, value)?;
        }
        Ok(statement)
    }

    fn explained(&self, sql: &str, error: rusqlite::Error) -> QueryError {
        if let Some(reason) = lock(&self.seen).refused.take() {
            return QueryError(reason);
        }
        if error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) {
            return QueryError(format!(
                "the query took more than {} s and was stopped",
                TIME_LIMIT.as_secs()
            ));
        }
        let (mut message, offset) = match error {
            rusqlite::Error::SqlInputError { msg, offset, .. } => (msg, offset),
            rusqlite::Error::SqliteFailure(_, Some(message)) => (message, -1),
            rusqlite::Error::MultipleStatement => (
                "there is more than one query, only one SELECT is allowed"
                    .to_string(),
                -1,
            ),
            rusqlite::Error::Empty => ("the query is empty".to_string(), -1),
            error => (error.to_string(), -1),
        };
        if message.starts_with("no such table") {
            let views: Vec<_> = self.views().collect();
            message += &format!(". There are: {}", views.join(", "));
        }
        let before = usize::try_from(offset).ok().and_then(|it| sql.get(..it));
        if let Some(before) = before
            && sql.trim_end().contains('\n')
        {
            let line = before.matches('\n').count() + 1;
            message += &format!(" (line {line} of the query)");
        }
        QueryError(message)
    }
}

const ONLY_SELECT: &str = "only one SELECT is allowed, it can begin with a WITH";

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

fn authorize(
    context: &AuthContext<'_>,
    known: &Known,
    seen: &mut Seen,
) -> Authorization {
    let views = &known.views;
    let refused = match context.action {
        AuthAction::Select | AuthAction::Recursive => return Authorization::Allow,
        AuthAction::Function { function_name } => {
            let is_forbidden = FORBIDDEN_FUNCTIONS
                .iter()
                .any(|name| name.eq_ignore_ascii_case(function_name));
            if !is_forbidden {
                return Authorization::Allow;
            }
            format!("the function {function_name} is not allowed")
        }
        AuthAction::Read {
            table_name,
            column_name,
        } => {
            if views.contains(table_name) {
                seen.views.insert(table_name.to_string());
                return Authorization::Allow;
            }
            // Without a column only the rows are counted, also those of a `WITH`, which has a name
            // that nobody knows here.
            let is_counted =
                column_name.is_empty() && !known.tables.contains(table_name);
            if is_counted || TABLE_FUNCTIONS.contains(&table_name) {
                return Authorization::Allow;
            }
            let is_open = OPEN_COLUMNS.iter().any(|(table, columns)| {
                *table == table_name
                    && (column_name.is_empty() || columns.contains(&column_name))
            });
            if let Some(view) = context.accessor.filter(|it| views.contains(*it))
                && is_open
            {
                seen.views.insert(view.to_string());
                return Authorization::Allow;
            }
            let views: Vec<_> = views.iter().map(String::as_str).collect();
            format!(
                "{table_name} cannot be read. There are: {}",
                views.join(", ")
            )
        }
        _ => ONLY_SELECT.to_string(),
    };
    // The first reason is that of the query, the others can come from what SQLite tries next.
    seen.refused.get_or_insert(refused);
    Authorization::Deny
}

fn cell(value: ValueRef<'_>) -> Cell {
    match value {
        ValueRef::Null => Cell::Null,
        ValueRef::Integer(number) => Cell::Integer(number),
        ValueRef::Real(number) => Cell::Real(number),
        ValueRef::Text(text) => {
            Cell::Text(String::from_utf8_lossy(text).into_owned())
        }
        ValueRef::Blob(blob) => Cell::Text(format!("{} bytes", blob.len())),
    }
}
