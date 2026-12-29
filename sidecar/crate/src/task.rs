use futures::StreamExt;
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
    pub async fn run<T: DeserializeOwned + JsonSchema>(
        &self,
        prompt: impl Into<Value>,
        options: Options,
    ) -> Result<Answer<T>> {
        let answer = self
            .answer(prompt.into(), schema_of::<T>(), options)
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
    pub async fn run_with_schema(
        &self,
        prompt: impl Into<Value>,
        schema: &Value,
        options: Options,
    ) -> Result<Answer<Value>> {
        let schema = Schema::new(schema)?;
        let answer = self
            .answer(prompt.into(), schema.for_claude(), options)
            .await?;

        schema.check(&answer.output)?;

        Ok(answer)
    }

    async fn answer(
        &self,
        prompt: Value,
        schema: Value,
        mut options: Options,
    ) -> Result<Answer<Value>> {
        let format = json!({ "type": "json_schema", "schema": schema });

        options.asks_permission = false;
        options.asks_input = false;
        options.other.insert("outputFormat".to_owned(), format);

        let (session, mut events, _) = self.open(options).await?;

        session.send(prompt).await?;

        loop {
            match events.next().await {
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
