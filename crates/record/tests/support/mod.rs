//! Records with schemas in a folder of the test.

use std::path::{Path, PathBuf};

use db::Database;
use record::{Cell, Loaded, Owner, Record, Records, Rows};
use serde_json::{Value, json};
use tempfile::TempDir;
use workspace::{LocalStore, WorkspaceId};

pub struct World {
    folder: TempDir,
    pub database: Database,
    pub records: Records,
}

impl World {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("schema")).unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        Self {
            folder,
            records: Records::new(database.clone()),
            database,
        }
    }

    /// With the kind `price_list` and the workspace `/code/shop`.
    pub fn with_prices() -> (Self, Owner) {
        let world = Self::new();
        world.schema("price_list", &prices());
        world.load_well();
        let owner = world.workspace("shop");
        (world, owner)
    }

    pub fn file(&self) -> PathBuf {
        self.folder.path().join("aigent.db")
    }

    pub fn schemas(&self) -> PathBuf {
        self.folder.path().join("schema")
    }

    pub fn schema(&self, kind: &str, schema: &Value) {
        self.schema_text(kind, &schema.to_string());
    }

    pub fn schema_text(&self, kind: &str, text: &str) {
        fs::write(self.schemas().join(format!("{kind}.json")), text).unwrap();
    }

    pub fn load(&self) -> Loaded {
        self.records.load_schemas(&self.schemas()).unwrap()
    }

    /// Nothing is to be told of the schemas.
    pub fn load_well(&self) {
        let problems = self.load().problems;
        assert!(problems.is_empty(), "{problems:?}");
    }

    pub fn projects(&self) -> project::LocalStore {
        project::LocalStore::new(self.database.clone())
    }

    pub fn workspaces(&self) -> LocalStore {
        LocalStore::new(self.database.clone())
    }

    pub fn workspace(&self, name: &str) -> Owner {
        let cwd = Path::new("/code").join(name);
        let row = self.workspaces().add_as(name, &cwd).unwrap();
        owner(row.id)
    }

    /// The rows as texts, a NULL is `-`.
    pub fn rows(&self, owner: &Owner, sql: &str) -> Vec<Vec<String>> {
        texts(&self.query(owner, sql).unwrap())
    }

    pub fn query(&self, owner: &Owner, sql: &str) -> Result<Rows, String> {
        let mut queries = self.records.queries(owner.clone()).unwrap();
        queries.rows(sql, 1000).map_err(|error| error.to_string())
    }
}

pub fn owner(workspace: WorkspaceId) -> Owner {
    Owner {
        workspace,
        project: None,
    }
}

pub fn texts(rows: &Rows) -> Vec<Vec<String>> {
    let text = |cell: &Cell| match cell {
        Cell::Null => "-".to_string(),
        cell => cell.to_string(),
    };
    rows.rows
        .iter()
        .map(|row| row.iter().map(text).collect())
        .collect()
}

pub fn prices() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "price": { "type": "number", "minimum": 0 },
            "active": { "type": "boolean" },
        },
        "required": ["name", "price"],
        "additionalProperties": false,
    })
}

pub fn price(owner: &Owner, key: &str, name: &str, price: f64) -> Record {
    record(
        owner,
        "price_list",
        Some(key),
        json!({ "name": name, "price": price, "active": price < 100.0 }),
    )
}

pub fn record(owner: &Owner, kind: &str, key: Option<&str>, data: Value) -> Record {
    Record {
        kind: kind.to_string(),
        owner: owner.clone(),
        key: key.map(str::to_string),
        data,
        run: None,
    }
}
