//! Converts the fields of events and spans to JSON.

use std::error::Error;
use std::fmt::Debug;

use serde_json::{Map, Value, json};
use tracing::field::{Field, Visit};

#[derive(Default)]
pub struct Fields(pub Map<String, Value>);

impl Fields {
    fn insert(&mut self, field: &Field, value: Value) {
        // The conversion from `log` adds the fields `log.*`, `NormalizeEvent` reads the place in
        // the code from them.
        if !field.name().starts_with("log.") {
            self.0.insert(field.name().to_string(), value);
        }
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.insert(field, json!(format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.insert(field, json!(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.insert(field, json!(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.insert(field, json!(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.insert(field, json!(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.insert(field, json!(value));
    }

    /// An error is written with all its causes, from the outer one to the original.
    fn record_error(&mut self, field: &Field, value: &(dyn Error + 'static)) {
        let mut chain = vec![value.to_string()];
        let mut source = value.source();
        while let Some(cause) = source {
            chain.push(cause.to_string());
            source = cause.source();
        }
        self.insert(field, json!(chain));
    }
}
