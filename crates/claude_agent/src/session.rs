use std::{
    collections::HashSet,
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use futures::{
    channel::mpsc::{UnboundedReceiver, unbounded},
    executor::block_on,
};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};
use serde_json::{Map, Value, json};

use crate::{
    About, ContextUsage, Effort, Error, Limits, McpServer, Message, Options, Page,
    PermissionMode, Result, Rewind, TaskOutput, Tool,
    conversations::{Conversations, Fork},
    dropped,
    event::Events,
    sidecar::{Feed, Sidecar, lock},
};

/// A method of the SDK and its arguments.
type Change = (&'static str, Value);

/// One conversation with Claude. Dropping it closes the conversation.
pub struct Session {
    /// Changes when [`edit`](Self::edit) starts Claude Code again.
    id: Mutex<String>,
    feed: Arc<Feed>,
    options: Options,
    /// What was changed since the start: the method and its arguments.
    changes: Mutex<Vec<Change>>,
    /// Ids of the messages sent here. Claude Code stores a message a while after it takes it.
    sent: Mutex<HashSet<String>>,
    sidecar: Sidecar,
}

/// When Claude takes a message that was sent in the middle of a turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    /// At once.
    Now,
    /// Before it goes on with the turn.
    Next,
    /// After the turn.
    Later,
}

impl Session {
    pub(crate) async fn open(
        sidecar: Sidecar,
        options: Options,
    ) -> Result<(Self, Events, About)> {
        let (sender, events) = unbounded();
        // Exists before the answer, so a dropped future closes what it has begun to open.
        let session = Self {
            id: Mutex::new(next_id()),
            feed: Arc::new(Feed::new(options.resume.clone(), sender)),
            options,
            changes: Mutex::default(),
            sent: Mutex::default(),
            sidecar,
        };
        let about = session.start(session.options.to_json()?).await?;

        Ok((session, events, about))
    }

    /// Starts Claude Code under the current id.
    async fn start(&self, options: Map<String, Value>) -> Result<About> {
        let tools: Vec<_> =
            self.options.tools.iter().map(Tool::definition).collect();

        self.listen();
        self.sidecar
            .request(
                "session/open",
                json!({
                    "session": self.id(),
                    "options": options,
                    "tools": tools,
                    "asksInput": self.options.asks_input,
                    "asksPermission": self.options.asks_permission,
                }),
            )
            .await
    }

    fn listen(&self) {
        self.sidecar
            .listen(&self.id(), Arc::clone(&self.feed), &self.options.tools);
    }

    fn id(&self) -> String {
        lock(&self.id).clone()
    }

    /// Id of the conversation, which [`Options::resume`] takes. It is known since the first message
    /// from Claude Code.
    #[must_use]
    pub fn conversation(&self) -> Option<String> {
        self.feed.conversation()
    }

    /// Replaces a message of the user, by the id from [`send`](Self::send) or from
    /// [`Conversations::messages`], and Claude answers the new one. Claude forgets the old message
    /// and all that came after it, though Claude Code keeps it in the file.
    ///
    /// What Claude does now is stopped, also in the background. Files stay as they are, call
    /// [`rewind_files`](Self::rewind_files) before to return them too. The session and its events
    /// go on, with the same model, mode and settings. Rules from
    /// [`Permission::allow_always`](crate::Permission::allow_always) that were only for this session are asked for again.
    ///
    /// The conversation keeps its id, with two exceptions. When the message is the first one, a new
    /// conversation begins. When it is from before a compaction, the conversation goes on in a copy.
    ///
    /// After an error the conversation is as it was. Dropping the future ends the session.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation has no such message or the
    /// session is over. [`Error::Ended`](crate::Error::Ended) when the program with the SDK has
    /// ended.
    pub async fn edit(
        &self,
        message: &str,
        content: impl Into<Value>,
    ) -> Result<String> {
        let content = content.into();
        let original = self.conversation();
        let found = self.start_before(message).await?;

        if self.feed.is_closed() {
            return Err(Error::Refused("The session is over".to_owned()));
        }
        if found.is_none() && !lock(&self.sent).contains(message) {
            return Err(Error::Refused(format!(
                "The conversation has no message {message}"
            )));
        }

        let old = std::mem::replace(&mut *lock(&self.id), next_id());
        let mut guard = Unfinished(Some(self));

        // The new one listens already, so it hears which questions are not needed any more. The old
        // one must end before the start, both would write to the same file.
        self.listen();
        self.sidecar.forget(&old);
        // Otherwise the turn would go on for a moment and could ask the model once more.
        let interrupted: Result<IgnoredAny> =
            self.call_in(&old, "interrupt", &json!([])).await;

        dropped::failed(interrupted, "the turn before the edit was not interrupted");

        self.close(&old).await?;

        let result = self.start_without(message, found).await;

        if result.is_err() {
            self.sidecar.forget(&self.id());
            self.close(&self.id()).await?;
            *lock(&self.id) = next_id();
            self.start_again(Start::whole(original)).await?;
        }

        guard.0 = None;
        result?;
        self.send(content).await
    }

    async fn start_without(
        &self,
        message: &str,
        found: Option<Start>,
    ) -> Result<()> {
        // Claude Code has ended, so now everything is stored. What still is not there never will be,
        // and the rest is what has to stay.
        let start = match found {
            Some(start) => start,
            None => self
                .start_before(message)
                .await?
                .unwrap_or_else(|| Start::whole(self.conversation())),
        };

        self.start_again(start).await
    }

    /// Finds where the conversation has to start to lack a message, or `None` when it is not stored.
    async fn start_before(&self, message: &str) -> Result<Option<Start>> {
        let Some(conversation) = self.conversation() else {
            return Ok(None);
        };
        let stored = Conversations::new(self.sidecar.clone(), None);
        let history = match stored.messages(&conversation, Page::default()).await {
            Ok(history) => history,
            // There is no file yet.
            Err(Error::Refused(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let Some(position) = history.iter().position(
            |stored| matches!(stored, Message::User(user) if user.uuid.as_deref() == Some(message)),
        ) else {
            return Ok(None);
        };
        let Some(previous) = position
            .checked_sub(1)
            .and_then(|index| history[index].uuid())
        else {
            return Ok(Some(Start::default()));
        };

        // Claude Code can start only at what it has left after the last compaction.
        let active = stored.active(&conversation).await?;

        if active
            .iter()
            .any(|message| message.uuid() == Some(previous))
        {
            return Ok(Some(Start {
                conversation: Some(conversation),
                at: Some(previous.to_owned()),
            }));
        }

        let copy = stored.fork(&conversation, Fork::after(previous)).await?;

        Ok(Some(Start::whole(Some(copy))))
    }

    async fn start_again(&self, start: Start) -> Result<()> {
        let mut options = self.options.to_json()?;

        for name in [
            "continue",
            "forkSession",
            "resume",
            "resumeSessionAt",
            "resumeDropsTurn",
            "sessionId",
        ] {
            options.remove(name);
        }
        if let Some(conversation) = &start.conversation {
            options.insert("resume".to_owned(), json!(conversation));
        }
        if let Some(at) = start.at {
            options.insert("resumeSessionAt".to_owned(), json!(at));
        }

        self.start(options).await?;
        self.feed.set_conversation(start.conversation);

        let changes = lock(&self.changes).clone();

        for (method, args) in changes {
            self.order(method, args).await?;
        }

        Ok(())
    }

    async fn close(&self, id: &str) -> Result<()> {
        let closed: Result<IgnoredAny> = self
            .sidecar
            .request("session/close", json!({ "session": id }))
            .await;

        match closed {
            // Claude Code may have ended before.
            Ok(_) | Err(Error::Refused(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Sends a message: text, or an array of content blocks of the Messages API. The answer comes
    /// as events, [`Message::Result`] is the end of a turn. Returns the id of the message, which
    /// [`rewind_files`](Self::rewind_files) takes.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn send(&self, content: impl Into<Value>) -> Result<String> {
        self.post(json!({ "session": self.id(), "content": content.into() }))
            .await
    }

    /// Sends a message and says when Claude takes it, if it works on another one now.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn send_with(
        &self,
        content: impl Into<Value>,
        priority: Priority,
    ) -> Result<String> {
        self.post(json!({ "session": self.id(), "content": content.into(), "priority": priority }))
            .await
    }

    /// Stops what Claude does now. The session goes on. Messages that Claude has not read yet are taken back,
    /// each of them is told by [`Message::Other`] of the type `command_lifecycle` with the state `cancelled`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn interrupt(&self) -> Result<()> {
        self.order("interrupt", json!([{ "cancelQueued": true }]))
            .await
    }

    /// Takes another model, or the default one, for the next answers.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code does not take the model.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn set_model(&self, model: Option<&str>) -> Result<()> {
        // A missing argument is the default model, `null` would be a name.
        let args = model.map_or_else(|| json!([]), |model| json!([model]));

        self.change("setModel", args).await
    }

    /// Changes when Claude has to ask.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code does not allow the mode.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn set_permission_mode(&self, mode: PermissionMode) -> Result<()> {
        self.change("setPermissionMode", json!([mode])).await
    }

    /// Changes how much Claude thinks.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code does not take it.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn set_effort(&self, effort: Effort) -> Result<()> {
        self.apply_settings(json!({ "effortLevel": effort })).await
    }

    /// Changes settings of Claude Code for this session, in the shape of `settings.json`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code does not take them.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn apply_settings(&self, settings: Value) -> Result<()> {
        self.change("applyFlagSettings", json!([settings])).await
    }

    /// How much of the limits of the account is used, or `None` when it has none, for example with a
    /// key of the API. Changes come as [`Message::RateLimit`].
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code cannot tell.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn limits(&self) -> Result<Option<Limits>> {
        #[derive(Deserialize)]
        struct Usage {
            rate_limits: Option<Limits>,
        }

        let method = "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET";
        let usage: Usage = self
            .call(method, json!([{ "skipBehaviors": true }]))
            .await?;

        Ok(usage.rate_limits)
    }

    /// Takes back a message that Claude has not begun to work on. Says whether it was in time.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn cancel(&self, message: &str) -> Result<bool> {
        self.call("cancelAsyncMessage", json!([message])).await
    }

    /// How full the context is, from the last answer and an estimate of its parts. An exact count of
    /// each part would ask the API.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when Claude Code cannot tell.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn context_usage(&self) -> Result<ContextUsage> {
        self.call("getContextUsage", json!([{ "detail": "summary" }]))
            .await
    }

    /// The MCP servers of the session.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn mcp_servers(&self) -> Result<Vec<McpServer>> {
        self.call("mcpServerStatus", json!([])).await
    }

    /// Connects an MCP server again.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such server or it does not
    /// connect. [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn reconnect_mcp_server(&self, name: &str) -> Result<()> {
        self.order("reconnectMcpServer", json!([name])).await
    }

    /// Turns an MCP server on or off.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such server.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn toggle_mcp_server(
        &self,
        name: &str,
        is_enabled: bool,
    ) -> Result<()> {
        self.change("toggleMcpServer", json!([name, is_enabled]))
            .await
    }

    /// Returns files to the state before a message, with
    /// [`enable_file_checkpointing`](crate::Options::enable_file_checkpointing). A dry run only says what
    /// would change.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the files were not kept or there is no such
    /// message. [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn rewind_files(
        &self,
        message: &str,
        is_dry_run: bool,
    ) -> Result<Rewind> {
        self.call("rewindFiles", json!([message, { "dryRun": is_dry_run }]))
            .await
    }

    /// Stops a task in the background, its id is in the news with the subtype `task_started`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such task.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn stop_task(&self, task: &str) -> Result<()> {
        self.order("stopTask", json!([task])).await
    }

    /// The end of what a command has written, also of one that has ended. The id of the task is in the
    /// news with the subtype `task_started`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such task.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn task_output(&self, task: &str) -> Result<TaskOutput> {
        self.call("getTaskOutput", json!([task])).await
    }

    /// The output of a command each time it grows. The stream does not know when the command ends,
    /// so drop it after the news with the subtype `task_notification`. It ends with the session.
    pub fn follow_task(&self, task: &str) -> UnboundedReceiver<TaskOutput> {
        const PAUSE: Duration = Duration::from_millis(250);

        let (sender, outputs) = unbounded();
        let (sidecar, id, task) = (self.sidecar.clone(), self.id(), task.to_owned());

        thread::spawn(move || {
            let params =
                json!({ "session": id, "method": "getTaskOutput", "args": [task] });
            let mut last = TaskOutput::default();

            while !sender.is_closed() {
                let Ok(output) = block_on(
                    sidecar.request::<TaskOutput>("session/call", params.clone()),
                ) else {
                    return;
                };

                if output != last {
                    last = output.clone();
                    // Nobody reads any more, which ends the loop.
                    dropped::unsent(
                        sender.unbounded_send(output),
                        "nobody reads the output of the task any more",
                    );
                }

                thread::sleep(PAUSE);
            }
        });

        outputs
    }

    /// Moves running commands to the background: the one with this id of the call, or all of them.
    /// The result is `false` when there is no command with the id.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the session is over.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn move_to_background(&self, tool_use: Option<&str>) -> Result<bool> {
        let args = tool_use.map_or_else(|| json!([]), |id| json!([id]));

        self.call("backgroundTasks", args).await
    }

    async fn post(&self, message: Value) -> Result<String> {
        #[derive(Deserialize)]
        struct Sent {
            uuid: String,
        }

        let Sent { uuid } = self.sidecar.request("session/send", message).await?;

        lock(&self.sent).insert(uuid.clone());

        Ok(uuid)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        args: Value,
    ) -> Result<T> {
        self.call_in(&self.id(), method, &args).await
    }

    async fn call_in<T: DeserializeOwned>(
        &self,
        id: &str,
        method: &str,
        args: &Value,
    ) -> Result<T> {
        let params = json!({ "session": id, "method": method, "args": args });

        self.sidecar.request("session/call", params).await
    }

    /// An order that a new start of Claude Code has to repeat.
    async fn change(&self, method: &'static str, args: Value) -> Result<()> {
        self.order(method, args.clone()).await?;

        note(&mut lock(&self.changes), method, args);

        Ok(())
    }

    async fn order(&self, method: &str, args: Value) -> Result<()> {
        let _: IgnoredAny = self.call(method, args).await?;

        Ok(())
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Session").field(&self.id()).finish()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let id = self.id();

        self.sidecar.forget(&id);

        let closed =
            self.sidecar
                .post("session/close", &json!({ "session": id }), None);

        // When the sidecar has ended, the session is over anyway.
        dropped::failed(closed, "the session was not closed");
    }
}

/// Where a conversation starts again.
#[derive(Default)]
struct Start {
    /// A new one when it is missing.
    conversation: Option<String>,
    /// The last message that stays, otherwise all of them.
    at: Option<String>,
}

impl Start {
    fn whole(conversation: Option<String>) -> Self {
        Self {
            conversation,
            at: None,
        }
    }
}

/// An edit after Claude Code was closed and before it runs again. Dropped, it says that the session
/// is over.
struct Unfinished<'session>(Option<&'session Session>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(session) = self.0 {
            let error = "The session has ended in the middle of an edit";

            session.sidecar.forget(&session.id());
            let closed = session.sidecar.post(
                "session/close",
                &json!({ "session": session.id() }),
                None,
            );

            dropped::failed(closed, "the session was not closed");
            session.feed.close(Some(error.to_owned()));
        }
    }
}

/// Settings add up. Of the other changes only the last one counts, for MCP servers of each name.
fn note(changes: &mut Vec<Change>, method: &'static str, args: Value) {
    let is_replaced = |(earlier, earlier_args): &Change| {
        *earlier == method
            && match method {
                "applyFlagSettings" => false,
                "toggleMcpServer" => earlier_args[0] == args[0],
                _ => true,
            }
    };

    changes.retain(|change| !is_replaced(change));
    changes.push((method, args));
}

fn next_id() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);

    format!("s{}", LAST.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures::StreamExt;
    use process::Environment;

    use super::*;
    use crate::{Event, program, sidecar::tests::script};

    /// Opens a session over a sidecar in shell and sends a message with the id `m`.
    async fn sent(then: &str) -> (Session, Events) {
        let answers = r#"read -r line; echo '{"id":2,"result":{}}'; read -r line; echo '{"id":3,"result":{"uuid":"m"}}'"#;
        let sidecar = Sidecar::start(script(&format!("{answers}; {then}")))
            .await
            .unwrap();
        let options = Options {
            resume: Some("c".to_owned()),
            ..Options::default()
        };
        let (session, events, _) = Session::open(sidecar, options).await.unwrap();

        assert_eq!(session.send("hi").await.unwrap(), "m");

        (session, events)
    }

    #[test]
    fn a_new_start_repeats_only_changes_that_count() {
        let mut changes = vec![];

        for (method, args) in [
            ("setModel", json!(["haiku"])),
            ("toggleMcpServer", json!(["docs", false])),
            ("applyFlagSettings", json!([{ "effortLevel": "low" }])),
            ("toggleMcpServer", json!(["mail", false])),
            ("setModel", json!(["opus"])),
            ("applyFlagSettings", json!([{ "outputStyle": "x" }])),
            ("toggleMcpServer", json!(["docs", true])),
        ] {
            note(&mut changes, method, args);
        }

        assert_eq!(
            changes,
            [
                ("applyFlagSettings", json!([{ "effortLevel": "low" }])),
                ("toggleMcpServer", json!(["mail", false])),
                ("setModel", json!(["opus"])),
                ("applyFlagSettings", json!([{ "outputStyle": "x" }])),
                ("toggleMcpServer", json!(["docs", true])),
            ]
        );
    }

    #[test]
    fn an_edit_without_the_sidecar_is_an_error() {
        block_on(async {
            let (session, mut events) = sent("read -r line").await;

            assert!(matches!(session.edit("m", "new").await, Err(Error::Ended)));
            assert!(matches!(events.next().await, Some(Event::Closed(Some(_)))));
            assert!(events.next().await.is_none());
        });
    }

    #[test]
    fn a_sidecar_that_ends_in_the_middle_of_an_edit_ends_the_session() {
        block_on(async {
            // It answers that there is no history and that the turn was interrupted, then it ends.
            let (session, mut events) = sent(
                r#"read -r line; echo '{"id":4,"error":{"message":"no file"}}'; read -r line; echo '{"id":5,"result":null}'; read -r line"#,
            )
            .await;

            assert!(matches!(session.edit("m", "new").await, Err(Error::Ended)));
            assert!(matches!(events.next().await, Some(Event::Closed(Some(_)))));
            assert!(events.next().await.is_none());
        });
    }

    #[test]
    fn a_dropped_edit_ends_the_session() {
        block_on(async {
            let (session, mut events) = sent(
                r#"read -r line; echo '{"id":4,"error":{"message":"no file"}}'; read -r line; echo '{"id":5,"result":null}'; read -r line; read -r line; read -r line"#,
            )
            .await;
            let edit = session.edit("m", "new");

            // The close is never answered.
            let waited =
                futures::future::select(Box::pin(edit), Box::pin(pause())).await;

            assert!(matches!(waited, futures::future::Either::Right(_)));
            drop(waited);

            let Some(Event::Closed(Some(error))) = events.next().await else {
                panic!("not closed")
            };

            assert!(error.contains("in the middle of an edit"));
            assert!(events.next().await.is_none());
        });
    }

    async fn pause() {
        let (sender, pause) = futures::channel::oneshot::channel();

        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            sender.send(()).unwrap();
        });
        pause.await.unwrap();
    }

    #[test]
    fn files_of_a_project_do_not_change_the_sidecar() {
        let project = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../sidecar/claude/src/testing.ts");

        fs::write(project.path().join(".env"), "FROM_PROJECT=yes").unwrap();
        fs::write(
            project.path().join("bunfig.toml"),
            "preload = [\"./missing.ts\"]",
        )
        .unwrap();

        let mut command =
            Environment::inherited().command(program::sidecar().unwrap());

        command.current_dir(project.path());

        let mut options = Options {
            cwd: Some(elsewhere.path().to_owned()),
            setting_sources: Some(vec![]),
            ..Options::default()
        };

        options
            .other
            .insert("pathToClaudeCodeExecutable".to_owned(), json!(stand_in));

        block_on(async {
            let sidecar = Sidecar::start(command).await.unwrap();
            let (session, mut events, _) =
                Session::open(sidecar, options).await.unwrap();

            session.send("env FROM_PROJECT").await.unwrap();

            let Some(Event::Message(Message::Assistant(answer))) =
                events.next().await
            else {
                panic!("no answer")
            };

            assert_eq!(answer.text(), "undefined");
        });
    }
}
