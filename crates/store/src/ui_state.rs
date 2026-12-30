//! The state of the window: a key and a value in JSON, whose shape is up to whoever writes it.

use domain::{BackendError, Result};
use rusqlite::OptionalExtension;
use serde_json::Value;

use crate::database::Store;

impl Store {
    /// What was kept under `key`, `None` when nothing was.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read or the value is no JSON.
    pub fn ui_state(&self, key: &str) -> Result<Option<Value>> {
        let what_failed = format!("The state of the window {key} could not be read");
        let text: Option<String> = self.read(&what_failed, |connection| {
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
            .map_err(|cause| BackendError::failed(what_failed, cause))
    }

    /// Keeps `value` under `key`, in place of what was there.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn set_ui_state(&self, key: &str, value: &Value) -> Result<()> {
        let what_failed =
            format!("The state of the window {key} could not be saved");
        let (key, value) = (key.to_string(), value.to_string());
        self.write(&what_failed, move |transaction| {
            transaction.execute(
                "INSERT INTO ui_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [key, value],
            )?;
            Ok(())
        })
    }

    /// A key that is not there is no error.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn remove_ui_state(&self, key: &str) -> Result<()> {
        let what_failed =
            format!("The state of the window {key} could not be removed");
        let key = key.to_string();
        self.write(&what_failed, move |transaction| {
            transaction.execute("DELETE FROM ui_state WHERE key = ?1", [key])?;
            Ok(())
        })
    }
}
