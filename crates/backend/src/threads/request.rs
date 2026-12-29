//! What Claude waits for: a question of Claude Code as the window shows it, and the answer of the user as
//! Claude Code reads it.

use std::path::{Component, Path, PathBuf};

use claude_agent::Permission;
use domain::{Choice, Decision, Grant, Mode, Question, Request, RequestKind};
use serde_json::{Map, Value};

use super::choices::mode_named;
use crate::edits;
use crate::transcript::tool;

/// The tool by which Claude lets the user choose.
const QUESTIONS: &str = "AskUserQuestion";

/// The tool by which Claude asks whether its plan is good.
const PLAN: &str = "ExitPlanMode";

/// Claude reads it when the user says no without a reason.
pub(super) const NOT_ALLOWED: &str = "The user did not allow this. Do not try it another way, ask what to do instead.";

/// The same for a plan.
const NOT_APPROVED: &str =
    "The user did not approve the plan. Ask what to change in it.";

/// The same for questions.
const NOT_ANSWERED: &str = "The user does not want to answer this now. Go on without the answer, or say what \
     you cannot do without it.";

/// Claude reads it in place of the answer to questions that cannot be read.
const UNREADABLE: &str = "The user cannot see this form. Ask the question as a plain text at the end of your \
     answer, the user will write back.";

/// By this Claude Code knows that a question was left without an answer.
const NO_ANSWER: &str = "[No preference]";

/// The settings of a workspace that Claude Code keeps out of git.
const LOCAL_SETTINGS: &str = ".claude/settings.local.json";

/// A question that waits, with the way to answer it.
pub(super) struct Asked {
    pub request: Request,
    permission: Permission,
}

impl Asked {
    /// `asker` is the task of the subagent that asks. A form that cannot be read is answered by itself, or
    /// Claude would wait for ever.
    pub fn new(
        permission: Permission,
        asker: Option<String>,
        cwd: &Path,
    ) -> Option<Self> {
        let kind = match permission.tool_name.as_str() {
            QUESTIONS => match questions(&permission.input) {
                Some(questions) => RequestKind::Questions(questions),
                None => {
                    tracing::warn!("a question of Claude cannot be read");
                    permission.deny(UNREADABLE);
                    return None;
                }
            },
            PLAN => {
                let plan = permission.input["plan"].as_str().unwrap_or_default();
                RequestKind::Plan(plan.trim().to_string())
            }
            _ => RequestKind::Permission(asked_permission(&permission, cwd)),
        };
        let request = Request {
            id: permission.id.to_string(),
            asker,
            kind,
        };
        Some(Self {
            request,
            permission,
        })
    }

    /// The mode that holds until the end of its Claude when the user allows it for good.
    pub(crate) fn granted_mode(&self) -> Option<Mode> {
        let mut suggestions = self.permission.suggestions.iter();
        let mode = suggestions.find_map(|it| it["mode"].as_str())?;
        mode_named(mode)
    }

    /// Whether the answer is one to this kind of a question.
    pub(crate) fn takes(&self, decision: &Decision) -> bool {
        match (&self.request.kind, decision) {
            (_, Decision::Deny(_)) => true,
            (RequestKind::Questions(questions), Decision::Answers(answers)) => {
                questions.len() == answers.len()
            }
            (RequestKind::Permission(permission), Decision::AllowAlways) => {
                !permission.grants.is_empty()
            }
            (RequestKind::Permission(_) | RequestKind::Plan(_), Decision::Allow) => {
                true
            }
            _ => false,
        }
    }

    pub fn answer(self, decision: &Decision) {
        match decision {
            Decision::Allow => self.permission.allow(),
            Decision::AllowAlways => self.permission.allow_always(),
            Decision::Deny(reason) => {
                let reason = match (reason.trim(), &self.request.kind) {
                    ("", RequestKind::Permission(_)) => NOT_ALLOWED,
                    ("", RequestKind::Plan(_)) => NOT_APPROVED,
                    ("", RequestKind::Questions(_)) => NOT_ANSWERED,
                    (reason, _) => reason,
                };
                self.permission.deny(reason);
            }
            Decision::Answers(answers) => {
                let mut input = self.permission.input.clone();
                if let RequestKind::Questions(questions) = &self.request.kind {
                    input["answers"] = answers_of(questions, answers);
                }
                self.permission.allow_with(input);
            }
        }
    }
}

/// From a question to its answer, more of them are divided by a comma.
fn answers_of(questions: &[Question], answers: &[Vec<String>]) -> Value {
    let pairs = questions.iter().zip(answers).map(|(question, answer)| {
        let answer = match answer.is_empty() {
            true => NO_ANSWER.to_string(),
            false => answer.join(", "),
        };
        (question.text.clone(), Value::from(answer))
    });
    Value::Object(pairs.collect::<Map<_, _>>())
}

/// `None` when something that the form needs is missing.
fn questions(input: &Value) -> Option<Vec<Question>> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let read = |question: &Value| {
        let choices = question["options"].as_array()?.iter().map(|it| Choice {
            label: text(&it["label"]),
            description: text(&it["description"]),
            preview: it["preview"].as_str().map(str::to_string),
        });
        Some(Question {
            text: question["question"].as_str()?.to_string(),
            header: text(&question["header"]),
            choices: choices.collect(),
            is_multiple: question["multiSelect"].as_bool().unwrap_or_default(),
        })
    };
    let questions = input["questions"].as_array()?.iter().map(read);
    let questions = questions.collect::<Option<Vec<_>>>()?;
    (!questions.is_empty()).then_some(questions)
}

fn asked_permission(asked: &Permission, cwd: &Path) -> domain::Permission {
    let is = |name: &str| asked.other.get(name) == Some(&Value::Bool(true));
    let input = tool::proposed(&asked.tool_name, &asked.input);
    // Claude Code describes some of the tools only by what is in the input already.
    let purposes = [
        asked.title.as_deref(),
        asked.description.as_deref(),
        asked.input["description"].as_str(),
    ];
    let mut purposes = purposes.into_iter().flatten();
    let purpose = purposes.find(|it| !it.is_empty() && !input.contains(*it));
    let grants = match is("suppressAlwaysAllowRule") {
        true => Vec::new(),
        false => asked.suggestions.iter().flat_map(grants_of).collect(),
    };
    domain::Permission {
        tool: asked.tool_name.clone(),
        purpose: purpose.map(str::to_string),
        input,
        patch: edits::proposed(&asked.tool_name, &asked.input, cwd),
        cwd: cwd.to_path_buf(),
        warnings: warnings(asked, cwd),
        grants,
        needs_care: is("defaultToNo"),
    }
}

fn warnings(asked: &Permission, cwd: &Path) -> Vec<String> {
    let is = |name: &str| asked.input[name] == Value::Bool(true);
    let mut warnings = Vec::new();
    let known = ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|name| asked.input[*name].as_str());
    let blocked = asked.other.get("blockedPath").and_then(Value::as_str);
    let mut outside: Vec<PathBuf> = Vec::new();
    for path in known.into_iter().chain(blocked) {
        let path = without_dots(&cwd.join(path));
        if !path.starts_with(cwd) && !outside.contains(&path) {
            outside.push(path);
        }
    }
    warnings.extend(
        outside.iter().map(|path| {
            format!("It is outside of the workspace: {}", path.display())
        }),
    );
    if is("dangerouslyDisableSandbox") {
        warnings.push("The command runs without the sandbox".to_string());
    }
    if is("run_in_background") {
        warnings.push("The command keeps running in the background".to_string());
    }
    let reason = asked.other.get("decisionReason").and_then(Value::as_str);
    warnings.extend(reason.map(str::to_string));
    warnings
}

/// The path without `.` and `..`, by its text alone: it need not exist.
fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

/// What one of the updates that Claude Code proposes would allow. One of an unknown shape is shown as it
/// is, the user has to see all that a yes for good does.
fn grants_of(update: &Value) -> Vec<Grant> {
    let place = match update["destination"].as_str().unwrap_or_default() {
        "session" => "until this Claude is closed".to_string(),
        "localSettings" => format!("in {LOCAL_SETTINGS} of the workspace"),
        "projectSettings" => "in .claude/settings.json of the workspace".to_string(),
        "userSettings" => {
            "in your settings of Claude Code, for all workspaces".to_string()
        }
        other => format!("in {other}"),
    };
    let texts = |name: &str| {
        let items = update[name].as_array().into_iter().flatten();
        items.filter_map(Value::as_str).collect::<Vec<_>>()
    };
    let is_allowing = update["behavior"] == "allow";
    let whats: Vec<String> = match update["type"].as_str().unwrap_or_default() {
        "addRules" if is_allowing => {
            let rules = update["rules"].as_array().into_iter().flatten();
            let rules = rules.map(|rule| {
                let tool = rule["toolName"].as_str().unwrap_or_default();
                match rule["ruleContent"].as_str() {
                    Some(content) => format!("{tool}: {content}"),
                    None => format!("{tool}, whatever it does"),
                }
            });
            rules.collect()
        }
        "addDirectories" => {
            let folders = texts("directories").into_iter();
            folders
                .map(|it| format!("Work in the folder {it}"))
                .collect()
        }
        "setMode" => {
            let mode = update["mode"].as_str().and_then(mode_named);
            let mode = mode.into_iter();
            mode.map(|it| format!("{}: {}", it.name(), it.description()))
                .collect()
        }
        _ => Vec::new(),
    };
    if whats.is_empty() {
        return vec![Grant {
            what: update.to_string(),
            place,
        }];
    }
    let grant = |what| Grant {
        what,
        place: place.clone(),
    };
    whats.into_iter().map(grant).collect()
}
