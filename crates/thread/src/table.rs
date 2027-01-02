//! What Aigent knows about the conversations of Claude Code. Their names, their archive and what was
//! said in them are kept by Claude Code itself.

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use db::{Changed, Database};
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use workspace::WorkspaceId;

use crate::{Error, ProfileId, SendMode, ThreadId};

/// The view of the threads that pages read.
const THREADS: &str = "threads";

/// What is known of one conversation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Meta {
    /// The id of the conversation.
    pub(crate) thread: ThreadId,
    /// `None` after the workspace was removed.
    pub(crate) workspace: Option<WorkspaceId>,
    /// The folder of the thread. A new workspace over it finds by it what was written there.
    pub(crate) cwd: PathBuf,
    pub(crate) unread: bool,
    /// The message that is being written.
    pub(crate) draft: String,
    /// When a thread was made that Claude Code has no conversation of yet.
    pub(crate) created: Option<SystemTime>,
    /// How Claude works in it, when that was chosen. The shape is up to whoever writes it.
    pub(crate) options: Option<Value>,
    /// The messages that wait until Claude finishes.
    pub(crate) queue: Vec<Waiting>,
    /// The profile that it was made under. `None` in what an older version has written, as the next one.
    pub(crate) profile: Option<ProfileId>,
    /// The folder of Claude Code that has the conversation. By it the thread is found after its profile was
    /// renamed or is gone.
    pub(crate) config_dir: Option<PathBuf>,
}

/// A message of the queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored")]
pub(crate) struct Waiting {
    pub(crate) text: String,
    pub(crate) mode: SendMode,
}

/// The forms it can have in the database.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    /// From when there was one way only, and that one waited for the end of all.
    Text(String),
    Whole {
        text: String,
        mode: SendMode,
    },
}

impl From<Stored> for Waiting {
    fn from(stored: Stored) -> Self {
        match stored {
            Stored::Text(text) => Self {
                text,
                mode: SendMode::WhenDone,
            },
            Stored::Whole { text, mode } => Self { text, mode },
        }
    }
}

impl Meta {
    /// Nothing is worth a record. That of a conversation says where it is, one that was not begun is nowhere.
    fn is_empty(&self) -> bool {
        !self.unread
            && self.draft.is_empty()
            && self.options.is_none()
            && self.queue.is_empty()
            && (self.config_dir.is_none() || self.created.is_some())
    }
}

/// The table. Copies are the same one.
#[derive(Clone)]
pub(crate) struct Table(pub(crate) Database);

impl Table {
    /// All that is known, of every workspace. There is little of it, so it is read at once.
    pub(crate) fn metas(&self) -> Result<Vec<Meta>, Error> {
        Ok(self.0.read(|it| {
            it.prepare(
                "SELECT conversation, workspace, cwd, unread, draft, created, options, queue, profile,
                     config_dir
                 FROM thread_meta ORDER BY conversation",
            )?
            .query_map([], meta)?
            .collect()
        })?)
    }

    /// Keeps it in place of what was known. When it says nothing, there is no record of it.
    pub(crate) fn set(&self, meta: &Meta) -> Result<(), Error> {
        let meta = meta.clone();
        let queue = json!(meta.queue).to_string();
        let has_changed = self.0.write(move |it| {
            let id = meta.thread.as_str();
            let before = in_view(it, id)?;
            // An older version let the user put a thread in a project, and pages can read that. So such a
            // row stays, and what it has of the project is never written.
            if meta.is_empty() {
                it.execute(
                    "DELETE FROM thread_meta WHERE conversation = ?1 AND NOT placed",
                    [id],
                )?;
                if in_view(it, id)?.is_none() {
                    return Ok(before.is_some());
                }
            }
            it.execute(
                "INSERT INTO thread_meta
                     (conversation, workspace, cwd, unread, draft, created, options, queue, profile,
                      config_dir)
                 VALUES (?1, (SELECT id FROM workspace WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (conversation) DO UPDATE SET
                     workspace = excluded.workspace, cwd = excluded.cwd,
                     unread = excluded.unread, draft = excluded.draft,
                     created = excluded.created, options = excluded.options,
                     queue = excluded.queue, profile = excluded.profile,
                     config_dir = excluded.config_dir",
                params![
                    id,
                    meta.workspace.as_ref().map(WorkspaceId::as_str),
                    meta.cwd.to_string_lossy(),
                    meta.unread,
                    meta.draft,
                    meta.created.and_then(milliseconds),
                    meta.options.as_ref().map(Value::to_string),
                    queue,
                    meta.profile.as_ref().map(ProfileId::as_str),
                    meta.config_dir.as_ref().map(|it| it.to_string_lossy()),
                ],
            )?;
            Ok::<_, Error>(before != in_view(it, id)?)
        })?;
        // A draft is saved while it is being written, and no page can see it.
        if has_changed {
            self.0.tell(&Changed::everywhere([THREADS.to_string()]));
        }
        Ok(())
    }

    /// Forgets a thread that is gone. One that is not known is no error.
    pub(crate) fn remove(&self, thread: &ThreadId) -> Result<(), Error> {
        let id = thread.to_string();
        self.0.write(move |it| {
            it.execute("DELETE FROM thread_meta WHERE conversation = ?1", [id])?;
            Ok::<_, Error>(())
        })?;
        self.0.tell(&Changed::everywhere([THREADS.to_string()]));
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

fn meta(row: &Row) -> rusqlite::Result<Meta> {
    let created: Option<u64> = row.get(5)?;
    let options: Option<String> = row.get(6)?;
    let queue: String = row.get(7)?;
    Ok(Meta {
        thread: ThreadId::new(row.get::<_, String>(0)?),
        workspace: row.get::<_, Option<String>>(1)?.map(WorkspaceId::new),
        cwd: PathBuf::from(row.get::<_, String>(2)?),
        unread: row.get(3)?,
        draft: row.get(4)?,
        created: created
            .map(|it| SystemTime::UNIX_EPOCH + Duration::from_millis(it)),
        options: options.map(|it| from_json(6, &it)).transpose()?,
        queue: from_json(7, &queue)?,
        profile: row.get::<_, Option<String>>(8)?.map(ProfileId::new),
        config_dir: row.get::<_, Option<String>>(9)?.map(PathBuf::from),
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
