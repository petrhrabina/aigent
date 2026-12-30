use std::{future::Future, pin::pin};

use futures::{
    FutureExt, StreamExt,
    future::{Either, pending, select},
    select_biased,
};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    Claude, Error, Event, Message, Options, Result, TurnResult, schema::Schema,
    tool::schema_of,
};

/// What a task ended with.
#[derive(Clone, Debug)]
pub struct Answer<T> {
    /// The output.
    pub output: T,
    /// What it cost, by the prices of the API.
    pub cost_usd: f64,
    /// Id of the conversation, which [`Options::resume`] takes.
    pub conversation: String,
}

impl Claude {
    /// Runs a step of a workflow: one question with one answer, which has to be a value of the type
    /// `T`. Nobody is asked for permissions, what is not allowed beforehand is denied.
    ///
    /// Dropping the future stops the work, so `try_join!` stops the other steps when one fails.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`](crate::Error::Failed) when Claude ends without the output,
    /// [`Error::Data`](crate::Error::Data) when that is no `T`, and those of
    /// [`Claude::open`](crate::Claude::open).
    pub async fn run<T: DeserializeOwned + JsonSchema>(
        &self,
        prompt: impl Into<Value>,
        options: Options,
    ) -> Result<Answer<T>> {
        let answer = self
            .answer(prompt.into(), schema_of::<T>(), options, pending(), |_| {})
            .await?;

        Ok(Answer {
            output: serde_json::from_value(answer.output)?,
            cost_usd: answer.cost_usd,
            conversation: answer.conversation,
        })
    }

    /// The same as [`run`](Self::run) with a JSON Schema that is known only at run time. The output
    /// is sure to fit it, formats included.
    ///
    /// The root of the schema has to say `"type": "object"` and references have to stay inside it.
    /// Without `$schema` it is read by draft 2020-12. Another schema is [`Error::Schema`] before
    /// Claude starts. Claude Code itself then refuses keywords it does not know, which are those of
    /// drafts after 7 and any made up.
    ///
    /// # Errors
    ///
    /// [`Error::Schema`](crate::Error::Schema) for a schema that cannot be used,
    /// [`Error::Failed`](crate::Error::Failed) when Claude ends without the output or it does not
    /// fit, and those of [`Claude::open`](crate::Claude::open).
    pub async fn run_with_schema(
        &self,
        prompt: impl Into<Value>,
        schema: &Value,
        options: Options,
    ) -> Result<Answer<Value>> {
        self.run_watched(prompt, schema, options, pending(), |_| {})
            .await
    }

    /// The same as [`run_with_schema`](Self::run_with_schema) for a step that somebody watches.
    ///
    /// `hear` gets each message as it comes. The last one is [`Message::Result`] with what the step
    /// has cost, also when it has failed.
    ///
    /// Once `stop` is done, Claude is told to stop, and the step ends with its last message, so its
    /// price is known too. How long to wait for that is up to the caller: dropping the future ends the
    /// step at once.
    ///
    /// # Errors
    ///
    /// Those of [`run_with_schema`](Self::run_with_schema).
    pub async fn run_watched(
        &self,
        prompt: impl Into<Value>,
        schema: &Value,
        options: Options,
        stop: impl Future<Output = ()>,
        hear: impl FnMut(&Message),
    ) -> Result<Answer<Value>> {
        let schema = Schema::new(schema)?;
        let answer = self
            .answer(prompt.into(), schema.for_claude(), options, stop, hear)
            .await?;

        schema.check(&answer.output)?;

        Ok(answer)
    }

    async fn answer(
        &self,
        prompt: Value,
        schema: Value,
        mut options: Options,
        stop: impl Future<Output = ()>,
        mut hear: impl FnMut(&Message),
    ) -> Result<Answer<Value>> {
        let format = json!({ "type": "json_schema", "schema": schema });

        options.asks_permission = false;
        options.asks_input = false;
        options.other.insert("outputFormat".to_owned(), format);

        let mut stop = pin!(stop.fuse());
        // Nothing has been asked yet, so nothing is paid for.
        let (session, mut events, _) =
            match select(stop.as_mut(), pin!(self.open(options))).await {
                Either::Left(_) => {
                    return Err(Error::Failed(
                        "It was stopped before Claude began".to_owned(),
                    ));
                }
                Either::Right((opened, _)) => opened?,
            };

        session.send(prompt).await?;

        loop {
            let event = select_biased! {
                () = stop => {
                    session.interrupt().await?;
                    continue;
                }
                event = events.next().fuse() => event,
            };

            if let Some(Event::Message(message)) = &event {
                hear(message);
            }

            match event {
                Some(Event::Message(Message::Result(result))) => {
                    return answer_of(result);
                }
                Some(Event::Closed(Some(error))) => {
                    return Err(Error::Failed(error));
                }
                Some(Event::Closed(None)) | None => return Err(Error::Ended),
                Some(_) => {}
            }
        }
    }
}

fn answer_of(result: TurnResult) -> Result<Answer<Value>> {
    let Some(output) = result.structured_output else {
        let detail = if result.errors.is_empty() {
            result.result.unwrap_or_default()
        } else {
            result.errors.join(", ")
        };

        return Err(Error::Failed(format!(
            "No output ({}): {detail}",
            result.subtype
        )));
    };

    Ok(Answer {
        output,
        cost_usd: result.total_cost_usd,
        conversation: result.session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(result: TurnResult) -> String {
        answer_of(result).unwrap_err().to_string()
    }

    #[test]
    fn an_answer_without_the_output_says_why() {
        let result = TurnResult {
            subtype: "error_max_turns".to_owned(),
            errors: vec!["one".to_owned(), "two".to_owned()],
            ..TurnResult::default()
        };

        assert_eq!(failure(result), "No output (error_max_turns): one, two");

        let result = TurnResult {
            subtype: "success".to_owned(),
            result: Some("I cannot".to_owned()),
            ..TurnResult::default()
        };

        assert_eq!(failure(result), "No output (success): I cannot");
    }
}
