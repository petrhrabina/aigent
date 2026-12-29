//! Workflows. One is data: steps, each a brick with its settings, joined by the JSON Schemas of what
//! they take and give. [`Engine`] checks it when it is made, runs it on threads of this process, and
//! writes each step down as soon as it ends. How a workflow is written is in `docs/workflows.md`.
//!
//! Prompts, answers and what is fetched are in the files of the runs and in the database, never in the
//! log of the application. Nothing here needs GPUI.

#![recursion_limit = "256"]

mod agent;
mod brick;
mod check;
mod checker;
mod definition;
mod engine;
mod fetch;
mod run;
mod said;
mod shape;
mod shared;
mod stop;

pub use agent::ClaudeSource;
pub use checker::Checker;
pub use definition::{Definition, Step};
pub use engine::{Engine, Setup, Start};
