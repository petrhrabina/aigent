//! A database with prices of two workspaces, and pages over it.

use db::Database;
use domain::{PageBlock, PageContent, PageProblem, WorkspaceId};
use pages::Template;
use record::{Owner, Record, Records};
use serde_json::{Value, json};
use tempfile::TempDir;
use workspace::LocalStore;

pub struct World {
    _folder: TempDir,
    pub records: Records,
    /// Has the prices.
    pub shop: Owner,
    /// Has nothing.
    pub empty: Owner,
}

impl World {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        let schema = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "price": { "type": "number" },
                "active": { "type": "boolean" },
            },
            "required": ["name", "price", "active"],
        });
        let schemas = folder.path().join("schema");
        fs::create_dir(&schemas).unwrap();
        fs::write(schemas.join("price_list.json"), schema.to_string()).unwrap();
        let records = Records::new(database.clone());
        assert!(records.load_schemas(&schemas).unwrap().problems.is_empty());
        let owner = |name: &str| Owner {
            workspace: WorkspaceId::new(
                LocalStore::new(database.clone())
                    .add_as(name, format!("/code/{name}").as_ref())
                    .unwrap()
                    .id
                    .as_str(),
            ),
            project: None,
        };
        let world = Self {
            shop: owner("shop"),
            empty: owner("empty"),
            _folder: folder,
            records,
        };
        world.write(
            "apple",
            json!({ "name": "Apple", "price": 12.5, "active": true }),
        );
        world.write(
            "bread",
            json!({ "name": "Bread | rye", "price": 40, "active": true }),
        );
        world.write(
            "salt",
            json!({ "name": "Salt", "price": 9, "active": false }),
        );
        world
    }

    pub fn write(&self, key: &str, data: Value) {
        let record = Record {
            kind: "price_list".to_string(),
            owner: self.shop.clone(),
            key: Some(key.to_string()),
            data,
            run: None,
        };
        self.records.write(vec![record]).unwrap();
    }

    pub fn page(&self, owner: &Owner, template: &str) -> PageContent {
        let template = Template::parse("page", template);
        let (page, _) =
            template.evaluate(&mut self.records.queries(owner.clone()).unwrap());
        // The quick answer is that of the whole page.
        let mut queries = self.records.queries(owner.clone()).unwrap();
        assert_eq!(template.is_offered(&mut queries).0, !page.blocks.is_empty());
        page
    }

    pub fn markdown(&self, template: &str) -> String {
        pages::markdown(&self.page(&self.shop, template))
    }
}

/// All problems of the page, also those inside of sections.
pub fn problems(blocks: &[PageBlock]) -> Vec<PageProblem> {
    let mut found = Vec::new();
    for block in blocks {
        match block {
            PageBlock::Problem(problem) => found.push(problem.clone()),
            PageBlock::Section { blocks, .. }
            | PageBlock::Details { blocks, .. } => found.extend(problems(blocks)),
            _ => {}
        }
    }
    found
}
