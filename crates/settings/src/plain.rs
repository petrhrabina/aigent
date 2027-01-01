//! TOML as plain values, without the places in the text.

use serde_json::{Map, Number, Value};
use toml_edit::{ImDocument, Item, TableLike};

use crate::{Problem, syntax};

/// All that is in the text, as plain values.
pub(crate) fn values(text: &str) -> Result<Value, Problem> {
    let document = ImDocument::parse(text).map_err(|it| syntax(text, &it))?;
    Ok(object(document.as_table()))
}

pub(crate) fn object(table: &dyn TableLike) -> Value {
    let items = table.iter();
    let items =
        items.filter_map(|(key, item)| Some((key.to_string(), plain(item)?)));
    Value::Object(items.collect::<Map<_, _>>())
}

/// The value without its place in the text. `None` for what no setting has, such as a date.
pub(crate) fn plain(item: &Item) -> Option<Value> {
    if let Some(table) = item.as_table_like() {
        return Some(object(table));
    }
    if let Some(tables) = item.as_array_of_tables() {
        return Some(tables.iter().map(|it| object(it)).collect());
    }
    plain_value(item.as_value()?)
}

fn plain_value(value: &toml_edit::Value) -> Option<Value> {
    use toml_edit::Value as Toml;
    Some(match value {
        Toml::String(text) => Value::from(text.value().as_str()),
        Toml::Integer(number) => Value::from(*number.value()),
        Toml::Float(number) => Value::Number(Number::from_f64(*number.value())?),
        Toml::Boolean(is_so) => Value::from(*is_so.value()),
        Toml::Array(items) => {
            let items = items.iter().map(plain_value);
            Value::Array(items.collect::<Option<Vec<_>>>()?)
        }
        Toml::InlineTable(table) => object(table),
        Toml::Datetime(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_list_of_tables_is_a_list() {
        let text = "[[a.b]]\nx = 1\n[[a.b]]\ny = [true]\n[[a.b.c]]\n";
        let expected =
            json!({ "a": { "b": [{ "x": 1 }, { "y": [true], "c": [{}] }] } });
        assert_eq!(values(text).unwrap(), expected);
    }
}
