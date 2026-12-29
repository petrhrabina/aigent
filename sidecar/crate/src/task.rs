use futures::StreamExt;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    Claude, Error, Event, Message, Options, Result, TurnResult, tool::schema_of,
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
        mut options: Options,
    ) -> Result<Answer<T>> {
        let format = json!({ "type": "json_schema", "schema": schema_of::<T>() });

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

fn answer_of<T: DeserializeOwned>(result: TurnResult) -> Result<Answer<T>> {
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
        output: serde_json::from_value(output)?,
        cost_usd: result.total_cost_usd,
        conversation: result.session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(result: TurnResult) -> String {
        answer_of::<u32>(result).unwrap_err().to_string()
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

    #[test]
    fn an_output_of_another_type_is_an_error() {
        let result = TurnResult {
            structured_output: Some(json!("text")),
            ..TurnResult::default()
        };

        assert!(matches!(answer_of::<u32>(result), Err(Error::Data(_))));
    }
}
