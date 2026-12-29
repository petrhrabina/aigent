use jsonschema::{ValidationError, Validator};
use serde_json::Value;

use crate::{Error, Result};

/// A JSON Schema that is known only at run time, checked before Claude starts.
pub(crate) struct Schema {
    value: Value,
    validator: Validator,
}

impl Schema {
    /// Nothing is read from the disk or from the net, so a reference has to stay inside the schema.
    pub(crate) fn new(schema: &Value) -> Result<Self> {
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(schema)
            .map_err(|error| Error::Schema(describe(&error)))?;

        // The output is an input of a tool, which is always an object. Claude Code takes other
        // schemas too, asks in vain and pays for it.
        if schema["type"] != "object" {
            return Err(Error::Schema(
                r#"its root has to say "type": "object""#.to_owned(),
            ));
        }

        Ok(Self {
            value: schema.clone(),
            validator,
        })
    }

    /// The schema for Claude Code. It knows only draft 7 and refuses the name of any other. What it
    /// does not know from a newer draft, it refuses by itself.
    pub(crate) fn for_claude(&self) -> Value {
        let mut schema = self.value.clone();

        if let Some(fields) = schema.as_object_mut() {
            fields.remove("$schema");
        }

        schema
    }

    /// Claude Code checks the output too, but not its formats and always by draft 7.
    pub(crate) fn check(&self, output: &Value) -> Result<()> {
        let problems: Vec<_> = self
            .validator
            .iter_errors(output)
            .map(|error| describe(&error))
            .collect();

        if problems.is_empty() {
            return Ok(());
        }

        Err(Error::Failed(format!(
            "The output does not fit the schema: {}",
            problems.join("; ")
        )))
    }
}

/// What is wrong and where, the root has no path.
fn describe(error: &ValidationError<'_>) -> String {
    match error.instance_path().as_str() {
        "" => error.to_string(),
        path => format!("{path}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn refusal(schema: &Value) -> String {
        match Schema::new(schema) {
            Err(Error::Schema(reason)) => reason,
            Err(error) => panic!("another error: {error}"),
            Ok(_) => panic!("accepted: {schema}"),
        }
    }

    fn with_count(count: &Value) -> Value {
        json!({ "type": "object", "properties": { "count": count } })
    }

    #[test]
    fn a_broken_schema_says_what_is_wrong_and_where() {
        for (count, reason) in [
            (json!({ "type": "integr" }), "/properties/count/type: "),
            (
                json!({ "type": "string", "pattern": "(" }),
                "/properties/count/pattern: ",
            ),
            (json!({ "$ref": "#/$defs/count" }), "/$defs/count"),
        ] {
            let said = refusal(&with_count(&count));

            assert!(said.contains(reason), "{said}");
        }

        let mut unknown = with_count(&json!({}));

        unknown["$schema"] = json!("https://example.com/schema");
        assert!(refusal(&unknown).contains("https://example.com/schema"));
        assert_ne!(refusal(&json!("text")), "");
    }

    #[test]
    fn a_reference_does_not_leave_the_schema() {
        for place in [
            "count.json",
            "file:///count.json",
            "https://example.com/count",
        ] {
            let said = refusal(&with_count(&json!({ "$ref": place })));

            assert!(said.contains("count"), "{said}");
        }
    }

    #[test]
    fn the_root_has_to_be_an_object() {
        for schema in [
            json!({ "type": "array" }),
            json!({ "properties": {} }),
            json!({}),
            json!(true),
        ] {
            assert!(refusal(&schema).contains(r#""type": "object""#));
        }
    }

    #[test]
    fn claude_code_does_not_get_the_draft() {
        for draft in [
            "http://json-schema.org/draft-07/schema#",
            "https://json-schema.org/draft/2020-12/schema",
        ] {
            let plain = with_count(&json!({ "type": "integer" }));
            let mut schema = plain.clone();

            schema["$schema"] = json!(draft);
            assert_eq!(Schema::new(&schema).unwrap().for_claude(), plain);
        }
    }

    #[test]
    fn an_output_that_does_not_fit_says_where() {
        let schema = Schema::new(&json!({
            "type": "object",
            "properties": {
                "day": { "type": "string", "format": "date" },
                "counts": { "type": "array", "items": { "$ref": "#/$defs/count" } },
            },
            "required": ["day"],
            "$defs": { "count": { "type": "integer", "exclusiveMinimum": 0 } },
        }))
        .unwrap();
        let problem = |output: &Value| schema.check(output).unwrap_err().to_string();

        assert!(
            schema
                .check(&json!({ "day": "2026-12-29", "counts": [1] }))
                .is_ok()
        );

        let said = problem(&json!({ "day": "today", "counts": [1, 0] }));

        assert!(
            said.contains("/day: ") && said.contains("/counts/1: "),
            "{said}"
        );
        assert!(problem(&json!({})).contains(r#"schema: "day""#));
    }
}
