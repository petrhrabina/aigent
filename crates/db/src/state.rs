//! What the application keeps for its next start: a key and a value in JSON, whose shape is up to whoever
//! writes it.

use std::sync::Arc;

use rusqlite::OptionalExtension;
use serde_json::Value;

use crate::{Database, Error};

impl Database {
    /// What was kept under `key`, `None` when nothing was.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read, or [`Error::NoJson`].
    pub fn state(&self, key: &str) -> Result<Option<Value>, Error> {
        let text: Option<String> = self.read(|connection| {
            connection
                .query_row(
                    "SELECT value FROM ui_state WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )
                .optional()
        })?;
        text.map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(|source| Error::NoJson {
                key: key.to_string(),
                source: Arc::new(source),
            })
    }

    /// Keeps `value` under `key`, in place of what was there.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn set_state(&self, key: &str, value: &Value) -> Result<(), Error> {
        let (key, value) = (key.to_string(), value.to_string());
        self.write(move |transaction| {
            transaction.execute(
                "INSERT INTO ui_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [key, value],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_is_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        assert_eq!(database.state("key").unwrap(), None);
        for value in [json!({ "a": [1.5, true] }), json!("text"), Value::Null] {
            database.set_state("key", &value).unwrap();
            assert_eq!(database.state("key").unwrap(), Some(value));
        }
    }

    /// Only JSON is written here, but the file can be changed by another program.
    #[test]
    fn what_is_not_json_is_refused_and_told() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        let database = Database::open(&path).unwrap();
        let other = Connection::open(&path).unwrap();
        let broken = "INSERT INTO ui_state VALUES ('key', '{ width')";
        other.execute(broken, []).unwrap_err();

        other
            .pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        other.execute(broken, []).unwrap();
        let error = database.state("key").unwrap_err();
        assert!(error.to_string().contains("key"), "{error}");
        assert_eq!(loadable::causes(&error).len(), 1);
    }
}
