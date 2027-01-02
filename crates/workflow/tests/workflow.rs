//! Workflows from their definition to what is left of a run. Claude Code is played by `StandInClaude`
//! of `sidecar/claude/src/testing.ts`, whose first word says what it does, and servers by one of the test.
//! Nothing is paid for.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "workflow/agents.rs"]
mod agents;
#[path = "workflow/check.rs"]
mod check;
#[path = "workflow/docs.rs"]
mod docs;
#[path = "workflow/fetch.rs"]
mod fetch;
#[path = "workflow/local.rs"]
mod local;
#[path = "workflow/pages.rs"]
mod pages;
#[path = "workflow/support.rs"]
mod support;
