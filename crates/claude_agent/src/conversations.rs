use std::{
    path::PathBuf,
    time::{Duration, SystemTime},
};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};
use serde_json::{Map, Value, json};

use crate::{Error, Message, Result, sidecar::Sidecar};

/// Conversations stored on this computer.
#[derive(Clone)]
pub struct Conversations {
    project: Option<PathBuf>,
    sidecar: Sidecar,
}

/// A part of a list, all of it by default.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Page {
    /// The most items.
    pub limit: Option<u32>,
    /// How many items to leave out from the beginning.
    pub offset: u32,
}

/// What a copy of a conversation is like, by default it is whole.
#[derive(Clone, Debug, Default)]
pub struct Fork {
    /// Where the copy ends.
    pub until: Option<Position>,
    /// The title, otherwise the one of the original with "(fork)".
    pub title: Option<String>,
}

/// A place in a conversation, by the id of a message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Position {
    /// Without the message, for example to ask otherwise.
    Before(String),
    /// With the message.
    After(String),
}

impl Fork {
    pub(crate) fn after(message: &str) -> Self {
        Self {
            until: Some(Position::After(message.to_owned())),
            title: None,
        }
    }
}

/// A stored conversation.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Conversation {
    /// What [`Options::resume`](crate::Options::resume) takes.
    pub session_id: String,
    /// The title, a summary or the first message.
    pub summary: String,
    /// The title from the user.
    pub custom_title: Option<String>,
    /// The first message.
    pub first_prompt: Option<String>,
    /// The folder.
    pub cwd: Option<PathBuf>,
    /// The branch of Git.
    pub git_branch: Option<String>,
    /// The tag from [`Conversations::tag`].
    pub tag: Option<String>,
    /// Whether it is archived.
    pub archived: bool,
    /// The last change.
    #[serde(deserialize_with = "time")]
    pub last_modified: Option<SystemTime>,
    /// The beginning.
    #[serde(deserialize_with = "time")]
    pub created_at: Option<SystemTime>,
}

impl Conversations {
    pub(crate) fn new(sidecar: Sidecar, project: Option<PathBuf>) -> Self {
        Self { project, sidecar }
    }

    /// The conversations, the last changed first.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversations cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn list(&self, page: Page) -> Result<Vec<Conversation>> {
        self.call("listSessions", vec![], json!(page)).await
    }

    /// One conversation, or `None` when it does not exist.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn get(&self, id: &str) -> Result<Option<Conversation>> {
        self.call("getSessionInfo", vec![json!(id)], json!({}))
            .await
    }

    /// What was said, from the beginning and also before compactions. A summary that Claude Code wrote
    /// for itself has [`User::is_compact_summary`](crate::User::is_compact_summary). Of the outputs of tools
    /// as data only those of changed files are here.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn messages(&self, id: &str, page: Page) -> Result<Vec<Message>> {
        self.call("readHistory", vec![json!(id)], json!(page)).await
    }

    /// What Claude Code has left of it after the last compaction.
    pub(crate) async fn active(&self, id: &str) -> Result<Vec<Message>> {
        self.call("getSessionMessages", vec![json!(id)], json!({}))
            .await
    }

    /// Ids of the subagents of a conversation.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn subagents(&self, id: &str) -> Result<Vec<String>> {
        self.call("listSubagents", vec![json!(id)], json!({})).await
    }

    /// What a subagent said.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn subagent_messages(
        &self,
        id: &str,
        agent: &str,
        page: Page,
    ) -> Result<Vec<Message>> {
        let args = vec![json!(id), json!(agent)];

        self.call("getSubagentMessages", args, json!(page)).await
    }

    /// What all the subagents said, in the order of [`Conversations::subagents`]. Unlike
    /// [`Conversations::subagent_messages`], those that changed a file have
    /// [`User::tool_use_result`](crate::User::tool_use_result).
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when the conversation cannot be read.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn all_subagent_messages(
        &self,
        id: &str,
    ) -> Result<Vec<Vec<Message>>> {
        self.call("readSubagents", vec![json!(id)], json!({})).await
    }

    /// Gives a conversation a title.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn rename(&self, id: &str, title: &str) -> Result<()> {
        self.order("renameSession", vec![json!(id), json!(title)])
            .await
    }

    /// Gives a conversation a tag or removes it.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn tag(&self, id: &str, tag: Option<&str>) -> Result<()> {
        self.order("tagSession", vec![json!(id), json!(tag)]).await
    }

    /// Hides a conversation from the lists of Claude Code.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn archive(&self, id: &str) -> Result<()> {
        self.order("archiveSession", vec![json!(id)]).await
    }

    /// Takes a conversation back from the archive.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn unarchive(&self, id: &str) -> Result<()> {
        self.order("unarchiveSession", vec![json!(id)]).await
    }

    /// Deletes a conversation for good.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn delete(&self, id: &str) -> Result<()> {
        self.order("deleteSession", vec![json!(id)]).await
    }

    /// Copies a conversation and returns the id of the copy.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`](crate::Error::Refused) when there is no such conversation or message.
    /// [`Error::Ended`](crate::Error::Ended) when the program with the SDK has ended.
    pub async fn fork(&self, id: &str, fork: Fork) -> Result<String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Copy {
            session_id: String,
        }

        let last = match fork.until {
            None => None,
            Some(Position::After(message)) => Some(message),
            Some(Position::Before(message)) => {
                Some(self.before(id, &message).await?)
            }
        };
        let options = json!({ "upToMessageId": last, "title": fork.title });
        let Copy { session_id } =
            self.call("forkSession", vec![json!(id)], options).await?;

        Ok(session_id)
    }

    /// Id of the message before the given one.
    async fn before(&self, id: &str, message: &str) -> Result<String> {
        let history = self.messages(id, Page::default()).await?;
        let position = history
            .iter()
            .position(|stored| stored.uuid() == Some(message));
        let previous = position
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| history[index].uuid());

        previous.map(str::to_owned).ok_or_else(|| {
            Error::Refused(format!(
                "The conversation has nothing before the message {message}"
            ))
        })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        mut args: Vec<Value>,
        options: Value,
    ) -> Result<T> {
        // The SDK knows only options that are missing, not `null`.
        let mut options: Map<String, Value> = serde_json::from_value(options)?;

        if let Some(project) = &self.project {
            options.insert("dir".to_owned(), json!(project.to_string_lossy()));
        }

        options.retain(|_, value| !value.is_null());
        args.push(Value::Object(options));

        self.sidecar
            .request("sdk/call", json!({ "method": method, "args": args }))
            .await
    }

    async fn order(&self, method: &str, args: Vec<Value>) -> Result<()> {
        let _: IgnoredAny = self.call(method, args, json!({})).await?;

        Ok(())
    }
}

/// Milliseconds since 1970, a file system may add their fractions.
fn time<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SystemTime>, D::Error> {
    let milliseconds: Option<f64> = Option::deserialize(deserializer)?;

    Ok(milliseconds
        .and_then(|milliseconds| {
            Duration::try_from_secs_f64(milliseconds / 1000.0).ok()
        })
        .and_then(|elapsed| SystemTime::UNIX_EPOCH.checked_add(elapsed)))
}
