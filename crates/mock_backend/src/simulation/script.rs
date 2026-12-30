//! The scripts of workflows: the steps, their length and price. They match the project `builders`.

use record::SchemaInfo;
use serde_json::Value;
use workflow::{Agent, Step, Workflow, WorkflowId};

/// The script of one workflow.
pub(crate) struct Script {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub result: &'static str,
    pub steps: &'static [StepScript],
    /// The name of the schema of what a run takes, and the schema.
    pub input: Option<(&'static str, &'static Value)>,
    /// The step on which the run always ends in an error.
    pub fails: Option<Failure>,
}

pub struct Failure {
    pub step: &'static str,
    pub error: &'static str,
}

pub(crate) struct StepScript {
    pub name: &'static str,
    pub description: &'static str,
    pub needs: &'static [&'static str],
    pub seconds: u64,
    pub cost_usd: f64,
    pub agents: &'static [AgentScript],
    pub output: Option<&'static Value>,
}

pub(crate) struct AgentScript {
    pub name: &'static str,
    pub max_cost_usd: f64,
    pub model: &'static str,
    pub effort: &'static str,
}

impl Script {
    pub fn find(id: &str) -> Option<&'static Self> {
        SCRIPTS.iter().find(|script| script.id == id)
    }

    pub fn workflow(&self) -> Workflow {
        Workflow {
            id: WorkflowId::new(self.id),
            name: self.name.into(),
            description: self.description.into(),
            result: self.result.into(),
            project: None,
            input: self.input.map(|(name, schema)| SchemaInfo {
                name: name.into(),
                schema: schema.clone(),
            }),
            steps: self.steps.iter().map(StepScript::step).collect(),
        }
    }
}

impl StepScript {
    fn step(&self) -> Step {
        Step {
            name: self.name.into(),
            description: self.description.into(),
            needs: self.needs.iter().map(ToString::to_string).collect(),
            agents: self
                .agents
                .iter()
                .map(|agent| Agent {
                    name: agent.name.into(),
                    max_cost_usd: agent.max_cost_usd,
                    model: agent.model.into(),
                    effort: agent.effort.into(),
                })
                .collect(),
        }
    }
}

const fn agent(name: &'static str, effort: &'static str) -> AgentScript {
    AgentScript {
        name,
        max_cost_usd: 1.0,
        model: "opus-5-6",
        effort,
    }
}

static ANALYST: [AgentScript; 1] = [agent("analyst", "high")];
static WRITER: [AgentScript; 1] = [agent("writer", "medium")];
static ANALYST_DUEL: [AgentScript; 2] =
    [agent("analyst", "high"), agent("challenger", "high")];
static ARCHITECT_DUEL: [AgentScript; 2] =
    [agent("architect", "medium"), agent("challenger", "medium")];
static DEFECT_TEAM: [AgentScript; 4] = [
    agent("analyst", "high"),
    agent("analyst_boundary", "high"),
    agent("analyst_callers", "high"),
    agent("challenger", "high"),
];

const fn step(
    needs: &'static [&'static str],
    name: &'static str,
    seconds: u64,
    cost_usd: f64,
    agents: &'static [AgentScript],
    description: &'static str,
) -> StepScript {
    StepScript {
        name,
        description,
        needs,
        seconds,
        cost_usd,
        agents,
        output: None,
    }
}

static SCRIPTS: [Script; 4] = [
    Script {
        id: "context",
        name: "Context",
        input: None,
        fails: None,
        description: "Finds out what the task is about, even without a merge request.",
        result: "The dossier of the task: clues, criteria, facts and a description of the solution.",
        steps: &[
            step(
                &[],
                "Context",
                1,
                0.0,
                &[],
                "Loads the task and its merge request.",
            ),
            step(
                &["Context"],
                "Timeline Agent",
                4,
                0.12,
                &ANALYST,
                "Searches the task and its comments for clues.",
            ),
            step(
                &["Context"],
                "History Agent",
                5,
                0.18,
                &ANALYST,
                "Searches the history of the repository for clues.",
            ),
            step(
                &["Timeline Agent", "History Agent"],
                "Clue Reviewer A",
                3,
                0.09,
                &ANALYST,
                "Judges the clues on its own.",
            ),
            step(
                &["Timeline Agent", "History Agent"],
                "Clue Reviewer B",
                4,
                0.09,
                &ANALYST,
                "Judges the same clues independently of reviewer A.",
            ),
            step(
                &["Clue Reviewer A", "Clue Reviewer B"],
                "Criteria Duel",
                4,
                0.31,
                &ANALYST_DUEL,
                "Two agents agree on what the solution has to meet.",
            ),
            step(
                &["Criteria Duel"],
                "Facts Duel",
                3,
                0.27,
                &ANALYST_DUEL,
                "Collects facts about the code for the criteria.",
            ),
            step(
                &["Facts Duel"],
                "Narrative Duel",
                3,
                0.22,
                &ARCHITECT_DUEL,
                "Describes the solution using the criteria and facts.",
            ),
            step(
                &["Narrative Duel"],
                "Dossier",
                1,
                0.0,
                &[],
                "Puts everything together for the review.",
            ),
        ],
    },
    Script {
        id: "statics",
        name: "Statics",
        input: None,
        fails: None,
        description: "Runs static analysis and the rules of the team, reports only new errors.",
        result: "The errors that the merge request added.",
        steps: &[
            step(
                &[],
                "Preparation",
                2,
                0.0,
                &[],
                "Loads the prepared worktree of the merge request.",
            ),
            step(
                &["Preparation"],
                "Static Analyse",
                7,
                0.0,
                &[],
                "Runs PHPStan, phpcs, Deptrac and the team's rules over both commits.",
            ),
        ],
    },
    Script {
        id: "review",
        name: "Review",
        input: None,
        fails: None,
        description: "Reviews the merge request, verifies each finding and writes the comments.",
        result: "A report with verified findings and drafts of comments.",
        steps: &[
            step(
                &[],
                "Preparation",
                1,
                0.0,
                &[],
                "Loads the dossier and the worktree of the merge request.",
            ),
            step(
                &["Preparation"],
                "Statics",
                1,
                0.0,
                &[],
                "Takes the errors from the last run of Statics.",
            ),
            step(
                &["Preparation"],
                "Assert Check",
                3,
                0.11,
                &ARCHITECT_DUEL,
                "Checks the assertions in tests.",
            ),
            step(
                &["Preparation"],
                "Naming Check",
                3,
                0.08,
                &ANALYST,
                "Checks names.",
            ),
            step(
                &["Preparation"],
                "Consistency Check",
                4,
                0.14,
                &ARCHITECT_DUEL,
                "Compares the change with the code around it.",
            ),
            step(
                &["Preparation"],
                "ADR Check",
                3,
                0.10,
                &ARCHITECT_DUEL,
                "Checks the architecture decisions.",
            ),
            step(
                &["Preparation"],
                "Operations Check",
                4,
                0.12,
                &ANALYST,
                "Looks for problems in production.",
            ),
            step(
                &["Preparation"],
                "Coverage Duel",
                6,
                0.35,
                &ANALYST_DUEL,
                "Verifies that each criterion has a test.",
            ),
            step(
                &["Preparation"],
                "Defect Agent",
                8,
                0.62,
                &DEFECT_TEAM,
                "Looks for bugs and proves them with a test.",
            ),
            step(
                &["Statics"],
                "Static Review Agent",
                4,
                0.15,
                &ANALYST,
                "Judges the errors from Statics.",
            ),
            step(
                &[
                    "Assert Check",
                    "Naming Check",
                    "Consistency Check",
                    "ADR Check",
                    "Operations Check",
                    "Coverage Duel",
                    "Defect Agent",
                    "Static Review Agent",
                ],
                "Gate Duel",
                5,
                0.41,
                &ANALYST_DUEL,
                "Verifies each finding and drops what cannot be proven.",
            ),
            step(
                &["Gate Duel"],
                "Voice Agent",
                3,
                0.13,
                &WRITER,
                "Writes the comments in the voice of the reviewer.",
            ),
            step(
                &["Voice Agent"],
                "Report",
                1,
                0.0,
                &[],
                "Puts the report together.",
            ),
        ],
    },
    Script {
        id: "release",
        name: "Release",
        input: None,
        fails: Some(Failure {
            step: "Publish",
            error: "The registry refused the package: version 0.4.0 already exists.",
        }),
        description: "Builds the project, writes the notes and publishes a new version.",
        result: "A published version with its release notes.",
        steps: &[
            step(&[], "Build", 3, 0.0, &[], "Compiles the optimized program."),
            step(
                &["Build"],
                "Tests",
                4,
                0.0,
                &[],
                "Runs all tests against the build.",
            ),
            step(
                &["Build"],
                "Release Notes",
                5,
                0.17,
                &ARCHITECT_DUEL,
                "Describes what has changed since the last version.",
            ),
            step(
                &["Tests", "Release Notes"],
                "Publish",
                2,
                0.0,
                &[],
                "Uploads the package to the registry.",
            ),
            step(
                &["Publish"],
                "Announce",
                2,
                0.05,
                &WRITER,
                "Writes the announcement of the version.",
            ),
        ],
    },
];

#[cfg(test)]
pub fn all() -> &'static [Script] {
    &SCRIPTS
}
