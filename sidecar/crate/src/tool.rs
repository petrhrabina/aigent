use std::{fmt, sync::Arc};

use schemars::{JsonSchema, generate::SchemaSettings};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub(crate) type Handler = Arc<dyn Fn(Value) -> Result<String, String> + Send + Sync>;

/// A function of this program that Claude can call. Claude sees it as `mcp__host__{name}`.
#[derive(Clone)]
pub struct Tool {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) input_schema: Value,
    pub(crate) handler: Handler,
}

impl Tool {
    /// The input is a struct, its documentation tells Claude what the fields mean. The handler runs on a thread of its own, so it may block. Claude reads its error as text.
    pub fn new<Input: DeserializeOwned + JsonSchema>(
        name: &str,
        description: &str,
        handler: impl Fn(Input) -> Result<String, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.to_owned(),
            description: description.to_owned(),
            input_schema: schema_of::<Input>(),
            handler: Arc::new(move |input| {
                handler(
                    serde_json::from_value(input)
                        .map_err(|error| error.to_string())?,
                )
            }),
        }
    }

    pub(crate) fn definition(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema,
        })
    }
}

impl fmt::Debug for Tool {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Tool")
            .field("name", &self.name)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// JSON Schema of a type without `$schema` and references, which not every reader understands.
pub(crate) fn schema_of<T: JsonSchema>() -> Value {
    SchemaSettings::draft07()
        .with(|settings| {
            settings.meta_schema = None;
            settings.inline_subschemas = true;
        })
        .into_generator()
        .into_root_schema_for::<T>()
        .to_value()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize, JsonSchema)]
    struct Place {
        /// Where it is.
        city: City,
    }

    #[derive(Deserialize, JsonSchema)]
    struct City {
        name: String,
    }

    #[test]
    fn a_tool_describes_its_input_without_references() {
        let tool =
            Tool::new("code", "Finds a code", |place: Place| Ok(place.city.name));
        let definition = tool.definition();
        let schema = &definition["inputSchema"];

        assert_eq!(definition["name"], "code");
        assert_eq!(definition["description"], "Finds a code");
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["city"]["description"], "Where it is.");
        assert_eq!(
            schema["properties"]["city"]["properties"]["name"]["type"],
            "string"
        );
        assert!(!definition.to_string().contains('$'));
        assert!(format!("{tool:?}").contains("Finds a code"));
    }

    #[test]
    fn a_wrong_input_is_an_error_for_claude() {
        let tool = Tool::new("code", "", |place: Place| Ok(place.city.name));

        assert_eq!(
            (tool.handler)(json!({ "city": { "name": "Brno" } })),
            Ok("Brno".to_owned())
        );
        assert!((tool.handler)(json!({})).unwrap_err().contains("city"));
    }
}
