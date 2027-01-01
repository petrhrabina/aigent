//! A brick: a kind of a step. Its settings are described by a JSON Schema, which is also the form in
//! which the user fills them in.

use std::{collections::BTreeMap, path::PathBuf};

use parking_lot::Mutex;
use serde_json::Value;
use workspace::WorkspaceId;

use crate::{BrickInfo, said::Said, shape::Shape, stop::Stop};

/// A step as it was planned.
#[derive(Clone, Copy)]
pub(crate) struct Plan<'a> {
    /// They fit the schema of the brick.
    pub(crate) settings: &'a Value,
    pub(crate) input: Option<&'a Shape>,
    pub(crate) output: &'a Shape,
    pub(crate) workspace: &'a WorkspaceId,
}

/// What is wrong with a setting: its path, such as `context/0/page`, and why.
pub(crate) type Wrong = (String, String);

pub(crate) trait Brick: Send + Sync {
    /// Its name and the schema of its settings.
    fn info(&self) -> BrickInfo;

    /// What the schema of the settings cannot say. It costs nothing and asks nobody.
    fn check(&self, plan: &Plan) -> Vec<Wrong>;

    /// Carries the step out, on a thread of its own. The output is checked by its schema after that.
    /// The error is for the user, and it is in the journal too: no prompt, no answer and no secret
    /// can be in it. It ends soon after `work.stop`.
    fn run(&self, plan: &Plan, work: &Work) -> Result<Value, String>;
}

/// A step that runs. What it says about itself meanwhile goes through here.
pub(crate) struct Work {
    /// It fits the schema of the input.
    pub(crate) input: Option<Value>,
    /// The pages that the input names, by these names and in Markdown.
    pub(crate) pages: Vec<(String, String)>,
    /// The folder that the run works in.
    pub(crate) cwd: PathBuf,
    /// An empty one, for a step that has no business in `cwd`.
    pub(crate) empty: PathBuf,
    pub(crate) stop: Stop,
    pub(crate) said: Box<dyn Fn(&Value) + Send + Sync>,
    pub(crate) cost_usd: Mutex<f64>,
    /// What a trial shows to the user, such as a page that was fetched.
    pub(crate) content: Mutex<Option<String>>,
}

impl Work {
    pub(crate) fn new(
        input: Option<Value>,
        pages: Vec<(String, String)>,
        cwd: PathBuf,
        empty: PathBuf,
        stop: Stop,
        said: impl Fn(&Value) + Send + Sync + 'static,
    ) -> Self {
        Self {
            input,
            pages,
            cwd,
            empty,
            stop,
            said: Box::new(said),
            cost_usd: Mutex::default(),
            content: Mutex::default(),
        }
    }

    /// Keeps each message in the file and lets the window know.
    pub(crate) fn keeping(
        file: Said,
        heard: impl Fn() + Send + Sync + 'static,
    ) -> impl Fn(&Value) + Send + Sync + 'static {
        move |message| {
            file.write(message);
            heard();
        }
    }
}

/// All bricks by their names.
pub(crate) struct Bricks(BTreeMap<String, (BrickInfo, Shape, Box<dyn Brick>)>);

impl Bricks {
    pub(crate) fn new(bricks: Vec<Box<dyn Brick>>) -> Self {
        let bricks = bricks.into_iter().map(|brick| {
            let info = brick.info();
            let settings = Shape::new(&info.name, info.settings.clone());
            let settings = settings.expect("the schema of a brick is right");
            (info.name.clone(), (info, settings, brick))
        });
        Self(bricks.collect())
    }

    pub(crate) fn infos(&self) -> Vec<BrickInfo> {
        self.0.values().map(|(info, ..)| info.clone()).collect()
    }

    /// The brick with what its settings have to fit.
    pub(crate) fn get(
        &self,
        name: &str,
    ) -> Option<(&BrickInfo, &Shape, &dyn Brick)> {
        let (info, settings, brick) = self.0.get(name)?;
        Some((info, settings, brick.as_ref()))
    }

    pub(crate) fn names(&self) -> String {
        self.0.keys().cloned().collect::<Vec<_>>().join(", ")
    }
}
