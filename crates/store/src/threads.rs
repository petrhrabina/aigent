//! What Aigent knows about the conversations of Claude Code. Their names, their archive and what was
//! said in them are kept by Claude Code itself.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use domain::{ProjectId, Result, ThreadId, WorkspaceId};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::database::Store;
use crate::views::{THREADS, ViewsChanged};

/// What is known of one conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadMeta {
    /// The id of the conversation.
    pub thread: ThreadId,
    /// `None` after the workspace was removed.
    pub workspace: Option<WorkspaceId>,
    /// The folder of the thread. A new workspace over it finds by it what was written there.
    pub cwd: PathBuf,
    /// The project the user has put it in.
    pub project: Option<ProjectId>,
    /// The user has said where it belongs, so `project` holds also when it is `None`.
    pub is_placed: bool,
    pub unread: bool,
    /// The message that is being written.
    pub draft: String,
    /// When a thread was made that Claude Code has no conversation of yet.
    pub created: Option<SystemTime>,
    /// How Claude works in it, when that was chosen. The shape is up to whoever writes it.
    pub options: Option<Value>,
    /// The messages that wait until Claude finishes.
    pub queue: Vec<String>,
}

impl ThreadMeta {
    /// Nothing is worth a record.
    fn is_empty(&self) -> bool {
        !self.is_placed
            && !self.unread
            && self.draft.is_empty()
            && self.options.is_none()
            && self.queue.is_empty()
    }
}

impl Store {
    /// All that is known, of every workspace. There is little of it, so it is read at once.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn thread_metas(&self) -> Result<Vec<ThreadMeta>> {
        self.read("What is known of the threads could not be read", |it| {
            it.prepare(
                "SELECT conversation, workspace, cwd, unread, draft, created, options, queue,
                     project, placed
                 FROM thread_meta ORDER BY conversation",
            )?
            .query_map([], thread_meta)?
            .collect()
        })
    }

    /// Keeps it in place of what was known. When it says nothing, there is no record of it.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn set_thread_meta(&self, meta: &ThreadMeta) -> Result<()> {
        let meta = meta.clone();
        let what_failed = "The state of the thread could not be saved";
        let has_changed = self.write(what_failed, move |it| {
            let id = meta.thread.as_str();
            let before = in_view(it, id)?;
            if meta.is_empty() {
                it.execute("DELETE FROM thread_meta WHERE conversation = ?1", [id])?;
                return Ok(before.is_some());
            }
            it.execute(
                "INSERT INTO thread_meta
                     (conversation, workspace, cwd, unread, draft, created, options, queue,
                      project, placed)
                 VALUES (?1, (SELECT id FROM workspace WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8,
                     ?9, ?10)
                 ON CONFLICT (conversation) DO UPDATE SET
                     workspace = excluded.workspace, cwd = excluded.cwd,
                     unread = excluded.unread, draft = excluded.draft,
                     created = excluded.created, options = excluded.options,
                     queue = excluded.queue, project = excluded.project,
                     placed = excluded.placed",
                params![
                    id,
                    meta.workspace.as_ref().map(WorkspaceId::as_str),
                    meta.cwd.to_string_lossy(),
                    meta.unread,
                    meta.draft,
                    meta.created.and_then(milliseconds),
                    meta.options.as_ref().map(Value::to_string),
                    Value::from(meta.queue.clone()).to_string(),
                    meta.project.as_ref().map(ProjectId::as_str),
                    meta.is_placed,
                ],
            )?;
            Ok(before != in_view(it, id)?)
        })?;
        // A draft is saved while it is being written, and no page can see it.
        if has_changed {
            self.tell(&ViewsChanged::everywhere([THREADS.to_string()]));
        }
        Ok(())
    }

    /// Forgets a thread that is gone. One that is not known is no error.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn remove_thread_meta(&self, thread: &ThreadId) -> Result<()> {
        let id = thread.to_string();
        self.write("The thread could not be forgotten", move |it| {
            it.execute("DELETE FROM thread_meta WHERE conversation = ?1", [id])?;
            Ok(())
        })?;
        self.tell(&ViewsChanged::everywhere([THREADS.to_string()]));
        Ok(())
    }
}

/// What a page can read of the thread, `None` when that is nothing.
fn in_view(connection: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT json_array(workspace, project, cwd, unread) FROM threads WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()
}

fn thread_meta(row: &Row) -> rusqlite::Result<ThreadMeta> {
    let created: Option<u64> = row.get(5)?;
    let options: Option<String> = row.get(6)?;
    let queue: String = row.get(7)?;
    Ok(ThreadMeta {
        thread: ThreadId::new(row.get::<_, String>(0)?),
        workspace: row.get::<_, Option<String>>(1)?.map(WorkspaceId::new),
        cwd: PathBuf::from(row.get::<_, String>(2)?),
        unread: row.get(3)?,
        draft: row.get(4)?,
        created: created
            .map(|it| SystemTime::UNIX_EPOCH + Duration::from_millis(it)),
        options: options.map(|it| from_json(6, &it)).transpose()?,
        queue: from_json(7, &queue)?,
        project: row.get::<_, Option<String>>(8)?.map(ProjectId::new),
        is_placed: row.get(9)?,
    })
}

fn from_json<T: DeserializeOwned>(column: usize, text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, error.into())
    })
}

fn milliseconds(time: SystemTime) -> Option<u64> {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis()).ok()
}
