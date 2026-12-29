//! What Aigent knows about the conversations of Claude Code. Their names, their archive and what was
//! said in them are kept by Claude Code itself.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use domain::{Result, ThreadId, WorkspaceId};
use rusqlite::{Row, params};

use crate::database::Store;

/// What is known of one conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadMeta {
    /// The id of the conversation.
    pub thread: ThreadId,
    /// `None` after the workspace was removed.
    pub workspace: Option<WorkspaceId>,
    /// The folder of the thread. A new workspace over it finds by it what was written there.
    pub cwd: PathBuf,
    pub unread: bool,
    /// The message that is being written.
    pub draft: String,
    /// When a thread was made that Claude Code has no conversation of yet.
    pub created: Option<SystemTime>,
}

impl Store {
    /// All that is known, of every workspace. There is little of it, so it is read at once.
    pub fn thread_metas(&self) -> Result<Vec<ThreadMeta>> {
        self.read("What is known of the threads could not be read", |it| {
            it.prepare(
                "SELECT conversation, workspace, cwd, unread, draft, created
                 FROM thread_meta ORDER BY conversation",
            )?
            .query_map([], thread_meta)?
            .collect()
        })
    }

    /// Keeps it in place of what was known. When it says nothing, there is no record of it.
    pub fn set_thread_meta(&self, meta: &ThreadMeta) -> Result<()> {
        let meta = meta.clone();
        self.write("The state of the thread could not be saved", move |it| {
            let id = meta.thread.as_str();
            if !meta.unread && meta.draft.is_empty() {
                // The link to a project says something too.
                it.execute(
                    "DELETE FROM thread_meta
                     WHERE conversation = ?1 AND project IS NULL",
                    [id],
                )?;
            }
            let created = meta.created.and_then(milliseconds);
            it.execute(
                "INSERT INTO thread_meta
                     (conversation, workspace, cwd, unread, draft, created)
                 SELECT ?1, (SELECT id FROM workspace WHERE id = ?2), ?3, ?4, ?5, ?6
                 WHERE ?4 OR ?5 <> '' OR EXISTS
                     (SELECT 1 FROM thread_meta WHERE conversation = ?1)
                 ON CONFLICT (conversation) DO UPDATE SET
                     workspace = excluded.workspace, cwd = excluded.cwd,
                     unread = excluded.unread, draft = excluded.draft,
                     created = excluded.created",
                params![
                    id,
                    meta.workspace.as_ref().map(WorkspaceId::as_str),
                    meta.cwd.to_string_lossy(),
                    meta.unread,
                    meta.draft,
                    created,
                ],
            )?;
            Ok(())
        })
    }

    /// Forgets a thread that is gone. One that is not known is no error.
    pub fn remove_thread_meta(&self, thread: &ThreadId) -> Result<()> {
        let id = thread.to_string();
        self.write("The thread could not be forgotten", move |it| {
            it.execute("DELETE FROM thread_meta WHERE conversation = ?1", [id])?;
            Ok(())
        })
    }
}

fn thread_meta(row: &Row) -> rusqlite::Result<ThreadMeta> {
    let created: Option<u64> = row.get(5)?;
    Ok(ThreadMeta {
        thread: ThreadId::new(row.get::<_, String>(0)?),
        workspace: row.get::<_, Option<String>>(1)?.map(WorkspaceId::new),
        cwd: PathBuf::from(row.get::<_, String>(2)?),
        unread: row.get(3)?,
        draft: row.get(4)?,
        created: created
            .map(|it| SystemTime::UNIX_EPOCH + Duration::from_millis(it)),
    })
}

fn milliseconds(time: SystemTime) -> Option<u64> {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis()).ok()
}
