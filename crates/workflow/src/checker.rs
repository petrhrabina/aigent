//! The check of workflows without an engine, for a world where none of them really runs.

use record::Owner;
use serde_json::Value;
use workspace::WorkspaceId;

use crate::{
    BrickInfo, Joint, Problem, agent,
    brick::{Brick, Bricks, Plan, Work, Wrong},
    check::{check, joints},
    definition::Definition,
    fetch,
};

/// A brick that can only be written down.
struct OnPaper {
    info: BrickInfo,
    check: fn(&Plan) -> Vec<Wrong>,
}

impl Brick for OnPaper {
    fn info(&self) -> BrickInfo {
        self.info.clone()
    }

    fn check(&self, plan: &Plan) -> Vec<Wrong> {
        (self.check)(plan)
    }

    fn run(&self, _: &Plan, _: &Work) -> Result<Value, String> {
        Err("Nothing runs without an engine".to_string())
    }
}

/// Knows the bricks of the engine and says the same as it, but for the pages that an agent reads: here
/// each of them is taken for a right one.
pub struct Checker {
    bricks: Bricks,
}

impl Default for Checker {
    fn default() -> Self {
        let brick =
            |info, check| Box::new(OnPaper { info, check }) as Box<dyn Brick>;
        Self {
            bricks: Bricks::new(vec![
                brick(agent::info(), agent::check),
                brick(fetch::info(), fetch::check),
            ]),
        }
    }
}

impl Checker {
    /// Those of the engine.
    #[must_use]
    pub fn bricks(&self) -> Vec<BrickInfo> {
        self.bricks.infos()
    }

    /// The workflow with its steps in the order of the engine, or all that is wrong with it. `schema`
    /// gives the JSON Schema of a name.
    ///
    /// # Errors
    ///
    /// All that is wrong with the definition, so that the user can repair it at once.
    pub fn check(
        &self,
        definition: &Value,
        schema: impl Fn(&str) -> Option<Value>,
    ) -> Result<Definition, Vec<Problem>> {
        // It matters only to pages.
        let owner = Owner {
            workspace: WorkspaceId::new(""),
            project: None,
        };
        let checked = check(definition, &owner, &self.bricks, schema);
        checked.map(|it| it.definition)
    }

    /// From which others each step can take its input.
    pub fn joints(
        &self,
        definition: &Value,
        schema: impl Fn(&str) -> Option<Value>,
    ) -> Vec<Joint> {
        joints(definition, schema)
    }
}
