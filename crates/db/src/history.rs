//! The tables, and how an older database gets them.

use rusqlite::{Connection, TransactionBehavior};

use crate::Error;

/// Each step moves the database one version on, `user_version` says how many it has behind it. What
/// was released does not change any more, a change of the tables is a new step at the end.
///
/// `icon` and `settings` of a workspace have no reader yet.
pub(crate) const STEPS: &[&str] = &["
    CREATE TABLE workspace (
        id       TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
        name     TEXT NOT NULL,
        cwd      TEXT NOT NULL UNIQUE,
        icon     TEXT,
        -- From 0, without gaps.
        position INTEGER NOT NULL,
        settings TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(settings))
    ) STRICT;

    CREATE TABLE ui_state (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL CHECK (json_valid(value))
    ) STRICT;
", "
    -- What Aigent knows of a conversation of Claude Code, which itself has the rest. A row is here only
    -- when it says something.
    CREATE TABLE thread_meta (
        conversation TEXT PRIMARY KEY NOT NULL,
        -- NULL after the workspace was removed. The folder joins them again when it comes back.
        workspace    TEXT REFERENCES workspace ON DELETE SET NULL,
        cwd          TEXT NOT NULL,
        -- Of phase 7, no table to point to yet.
        project      TEXT,
        unread       INTEGER NOT NULL DEFAULT 0 CHECK (unread IN (0, 1)),
        -- The message that is being written.
        draft        TEXT NOT NULL DEFAULT '',
        -- In milliseconds since 1970, of a thread that Claude Code has no conversation of yet.
        created      INTEGER
    ) STRICT;
", "
    -- How Claude works in the thread, NULL when nothing was chosen.
    ALTER TABLE thread_meta ADD COLUMN options TEXT CHECK (json_valid(options));
    -- The messages that wait until Claude finishes, an array of texts.
    ALTER TABLE thread_meta ADD COLUMN queue TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(queue));
", "
    -- What programs and agents found out, the data of pages. Each kind has a JSON Schema and a view.
    CREATE TABLE record (
        id        INTEGER PRIMARY KEY,
        kind      TEXT NOT NULL,
        -- NULL after the workspace was removed. A new one over its folder, `cwd`, takes the record back.
        workspace TEXT REFERENCES workspace ON DELETE SET NULL,
        cwd       TEXT,
        -- NULL when it is of the whole workspace. Of phase 7, no table to point to yet.
        project   TEXT,
        -- A record with the same key is this one again. NULL in one that is never written anew.
        key       TEXT,
        data      TEXT NOT NULL CHECK (json_valid(data)),
        -- When it was written last, in milliseconds since 1970.
        time      INTEGER NOT NULL,
        -- The run that wrote it, NULL when it was no run.
        run       TEXT
    ) STRICT;
    CREATE INDEX record_owner ON record (kind, workspace, project);
    CREATE UNIQUE INDEX record_key ON record (kind, workspace, key, coalesce(project, ''))
        WHERE key IS NOT NULL;

    -- The schemas by which the views of kinds were made, to know that one has changed or is gone.
    CREATE TABLE schema (
        kind   TEXT PRIMARY KEY NOT NULL,
        schema TEXT NOT NULL CHECK (json_valid(schema))
    ) STRICT;

    -- What the templates of the user read. Their names and columns stay, a new column comes last.
    CREATE VIEW workspaces (id, name, cwd, position) AS
        SELECT id, name, cwd, position FROM workspace;
    CREATE VIEW threads (id, workspace, project, cwd, unread) AS
        SELECT conversation, workspace, project, cwd, unread FROM thread_meta
        WHERE workspace IS NOT NULL;
", "
    -- A long-lived context of work.
    CREATE TABLE project (
        id          TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
        -- The main folder of its workspace. By it a workspace that was removed and added again has its
        -- projects back.
        cwd         TEXT NOT NULL,
        name        TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        archived    INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))
    ) STRICT;
    CREATE UNIQUE INDEX project_name ON project (cwd, name COLLATE NOCASE);

    -- What git does not know of a worktree. The row stays after the worktree is gone, so that the
    -- threads that ran in its folder are found and stay with the project.
    CREATE TABLE worktree (
        cwd     TEXT PRIMARY KEY NOT NULL,
        -- The main folder of its workspace.
        main    TEXT NOT NULL,
        -- NULL when it is in none, as one that was made in a terminal.
        project TEXT REFERENCES project ON DELETE SET NULL
    ) STRICT;
    CREATE INDEX worktree_main ON worktree (main);

    -- Whether the user has said where the thread belongs. Then `project` holds also when it is NULL,
    -- and otherwise the folder decides.
    ALTER TABLE thread_meta ADD COLUMN placed INTEGER NOT NULL DEFAULT 0 CHECK (placed IN (0, 1));

    CREATE VIEW projects (id, workspace, name, description, archived) AS
        SELECT project.id, workspace.id, project.name, project.description, project.archived
        FROM project JOIN workspace ON workspace.cwd = project.cwd;
", "
    -- The definition is JSON by docs/workflows.md. `cwd` is as in `record`.
    CREATE TABLE workflow (
        id         TEXT PRIMARY KEY NOT NULL,
        workspace  TEXT REFERENCES workspace ON DELETE SET NULL,
        cwd        TEXT,
        -- NULL when it is of the whole workspace.
        project    TEXT,
        name       TEXT NOT NULL,
        definition TEXT NOT NULL CHECK (json_valid(definition))
    ) STRICT;
    CREATE INDEX workflow_owner ON workflow (workspace);

    -- It outlives its workflow, so it has the name and the definition by which it ran.
    CREATE TABLE run (
        id         TEXT PRIMARY KEY NOT NULL,
        workflow   TEXT NOT NULL,
        workspace  TEXT REFERENCES workspace ON DELETE SET NULL,
        cwd        TEXT,
        project    TEXT NOT NULL,
        worktree   TEXT,
        name       TEXT NOT NULL,
        definition TEXT NOT NULL CHECK (json_valid(definition)),
        input      TEXT CHECK (json_valid(input)),
        state      TEXT NOT NULL CHECK (state IN ('running', 'done', 'failed', 'cancelled')),
        -- Times are in milliseconds since 1970.
        started    INTEGER NOT NULL,
        ended      INTEGER,
        archived   INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))
    ) STRICT;
    CREATE INDEX run_owner ON run (workspace, started);

    CREATE TABLE run_step (
        run      TEXT NOT NULL REFERENCES run ON DELETE CASCADE,
        position INTEGER NOT NULL,
        step     TEXT NOT NULL,
        state    TEXT NOT NULL
            CHECK (state IN ('waiting', 'running', 'done', 'failed', 'cancelled')),
        started  INTEGER,
        ended    INTEGER,
        cost_usd REAL NOT NULL DEFAULT 0,
        output   TEXT CHECK (json_valid(output)),
        error    TEXT,
        PRIMARY KEY (run, position),
        UNIQUE (run, step)
    ) STRICT;

    CREATE VIEW runs (id, workflow, workspace, project, name, state, started, ended, cost_usd) AS
        SELECT id, workflow, workspace, project, name, state,
            datetime(started / 1000, 'unixepoch'), datetime(ended / 1000, 'unixepoch'),
            (SELECT total(cost_usd) FROM run_step WHERE run_step.run = run.id)
        FROM run WHERE workspace IS NOT NULL;
", "
    -- What a workspace that is going away had waits for the next one over the same folder.
    CREATE TRIGGER workspace_goes BEFORE DELETE ON workspace BEGIN
        UPDATE record   SET cwd = OLD.cwd WHERE workspace = OLD.id;
        UPDATE workflow SET cwd = OLD.cwd WHERE workspace = OLD.id;
        UPDATE run      SET cwd = OLD.cwd WHERE workspace = OLD.id;
    END;
    CREATE TRIGGER workspace_comes AFTER INSERT ON workspace BEGIN
        UPDATE record   SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE workflow SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE run      SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
    END;
", "
    -- The main folder of the repository, which is a workspace too. It is `cwd` itself but in a worktree. Who
    -- does not say it adds a main folder. A worktree goes out of the list with its repository.
    ALTER TABLE workspace ADD COLUMN main TEXT REFERENCES workspace (cwd) ON DELETE CASCADE;
    UPDATE workspace SET main = cwd;
    CREATE TRIGGER workspace_main AFTER INSERT ON workspace WHEN NEW.main IS NULL BEGIN
        UPDATE workspace SET main = NEW.cwd WHERE id = NEW.id;
    END;

    -- Pages, records, workflows and runs are of the repository. What waits for a worktree, from when its folder
    -- was a workspace by itself, waits on.
    DROP TRIGGER workspace_comes;
    CREATE TRIGGER workspace_comes AFTER INSERT ON workspace
        WHEN coalesce(NEW.main, NEW.cwd) = NEW.cwd
    BEGIN
        UPDATE record   SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE workflow SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE run      SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
    END;
    CREATE TRIGGER record_of_worktree BEFORE INSERT ON record
        WHEN (SELECT main <> cwd FROM workspace WHERE id = NEW.workspace)
    BEGIN
        SELECT RAISE(ABORT, 'a record is of the repository and not of its worktree');
    END;
    CREATE TRIGGER workflow_of_worktree BEFORE INSERT ON workflow
        WHEN (SELECT main <> cwd FROM workspace WHERE id = NEW.workspace)
    BEGIN
        SELECT RAISE(ABORT, 'a workflow is of the repository and not of its worktree');
    END;
    CREATE TRIGGER run_of_worktree BEFORE INSERT ON run
        WHEN (SELECT main <> cwd FROM workspace WHERE id = NEW.workspace)
    BEGIN
        SELECT RAISE(ABORT, 'a run is of the repository and not of its worktree');
    END;

    -- For a template a workspace is still a repository, and the position is still without gaps.
    DROP VIEW workspaces;
    CREATE VIEW workspaces (id, name, cwd, position) AS
        SELECT id, name, cwd,
            (SELECT count(*) FROM workspace AS other
             WHERE other.main = other.cwd AND other.position < workspace.position)
        FROM workspace WHERE main = cwd;
    DROP VIEW projects;
    CREATE VIEW projects (id, workspace, name, description, archived) AS
        SELECT project.id, workspace.id, project.name, project.description, project.archived
        FROM project JOIN workspace ON workspace.cwd = project.cwd
        WHERE workspace.main = workspace.cwd;
", "
    -- The profile of Claude Code that the thread was made under, and the folder of Claude Code with its
    -- conversation. NULL in a row from before, then the conversation is looked for in all folders.
    ALTER TABLE thread_meta ADD COLUMN profile TEXT;
    ALTER TABLE thread_meta ADD COLUMN config_dir TEXT;
", "
    -- A run is of the workspace and has no project, only those from before have one. `project` of a workflow has
    -- no reader any more. Only a new table can lose a NOT NULL. What names the old one goes before it, or SQLite
    -- does not let the new one take its name.
    DROP VIEW runs;
    DROP TRIGGER workspace_goes;
    DROP TRIGGER workspace_comes;
    CREATE TABLE new_run (
        id         TEXT PRIMARY KEY NOT NULL,
        workflow   TEXT NOT NULL,
        workspace  TEXT REFERENCES workspace ON DELETE SET NULL,
        cwd        TEXT,
        project    TEXT,
        -- Its folder, NULL is the main one.
        worktree   TEXT,
        name       TEXT NOT NULL,
        definition TEXT NOT NULL CHECK (json_valid(definition)),
        input      TEXT CHECK (json_valid(input)),
        state      TEXT NOT NULL CHECK (state IN ('running', 'done', 'failed', 'cancelled')),
        -- Times are in milliseconds since 1970.
        started    INTEGER NOT NULL,
        ended      INTEGER,
        archived   INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
        -- The pages that the input names, by their names and in Markdown as they were at the start.
        pages      TEXT CHECK (json_valid(pages))
    ) STRICT;
    -- Runs of the same time are in the order of their rowid.
    INSERT INTO new_run (rowid, id, workflow, workspace, cwd, project, worktree, name, definition, input, state,
                         started, ended, archived)
        SELECT rowid, id, workflow, workspace, cwd, project, worktree, name, definition, input, state,
               started, ended, archived
        FROM run;
    -- The keys are off in a step, so the steps of the runs stay.
    DROP TABLE run;
    ALTER TABLE new_run RENAME TO run;
    CREATE INDEX run_owner ON run (workspace, started);

    CREATE VIEW runs (id, workflow, workspace, project, name, state, started, ended, cost_usd) AS
        SELECT id, workflow, workspace, project, name, state,
            datetime(started / 1000, 'unixepoch'), datetime(ended / 1000, 'unixepoch'),
            (SELECT total(cost_usd) FROM run_step WHERE run_step.run = run.id)
        FROM run WHERE workspace IS NOT NULL;
    CREATE TRIGGER workspace_goes BEFORE DELETE ON workspace BEGIN
        UPDATE record   SET cwd = OLD.cwd WHERE workspace = OLD.id;
        UPDATE workflow SET cwd = OLD.cwd WHERE workspace = OLD.id;
        UPDATE run      SET cwd = OLD.cwd WHERE workspace = OLD.id;
    END;
    CREATE TRIGGER workspace_comes AFTER INSERT ON workspace
        WHEN coalesce(NEW.main, NEW.cwd) = NEW.cwd
    BEGIN
        UPDATE record   SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE workflow SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
        UPDATE run      SET workspace = NEW.id, cwd = NULL WHERE workspace IS NULL AND cwd = NEW.cwd;
    END;
    CREATE TRIGGER run_of_worktree BEFORE INSERT ON run
        WHEN (SELECT main <> cwd FROM workspace WHERE id = NEW.workspace)
    BEGIN
        SELECT RAISE(ABORT, 'a run is of the repository and not of its worktree');
    END;
"];

/// Takes the steps that the database does not have yet, each in a transaction of its own. The
/// version is read in it too, so two programs that start at once do not take a step twice.
pub(crate) fn move_on(
    connection: &mut Connection,
    steps: &[&str],
) -> Result<(), Error> {
    // With the keys on, a step that makes a table anew would delete what points to the old one. It
    // cannot be changed inside a transaction.
    connection.pragma_update(None, "foreign_keys", false)?;
    loop {
        let transaction =
            connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: usize =
            transaction
                .pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > steps.len() {
            return Err(Error::Newer {
                version,
                known: steps.len(),
            });
        }
        let Some(step) = steps.get(version) else {
            break;
        };
        transaction.execute_batch(step)?;
        if transaction
            .prepare("PRAGMA foreign_key_check")?
            .exists([])?
        {
            return Err(Error::Broken(version + 1));
        }
        transaction.pragma_update(None, "user_version", version + 1)?;
        transaction.commit()?;
    }
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}
