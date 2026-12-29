//! A small workflow: two agents look at a file side by side, a third one judges what they found.
//!
//! `cargo run --example workflow -- src/lib.rs`

use std::{error::Error, sync::Arc};

use claude_agent::{Answer, Claude, Options, Settings, SystemPrompt, Tool};
use futures::{executor::block_on, try_join};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
struct Finding {
    line: usize,
    /// One sentence that says what is wrong and when it shows.
    problem: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct Findings {
    findings: Vec<Finding>,
}

#[derive(Deserialize, JsonSchema)]
struct Lines {
    /// The first line, counted from 1.
    from: usize,
    /// The last line.
    to: usize,
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("Usage: workflow FILE")?;
    let source: Arc<str> = std::fs::read_to_string(path)?.into();

    block_on(review(&source))
}

async fn review(source: &Arc<str>) -> Result<(), Box<dyn Error>> {
    let claude = Claude::start(Settings::default()).await?;
    let look = |what: &str| {
        step(
            &claude,
            source,
            format!(
                "Read the whole file and find {what}. Report only what you are sure of."
            ),
        )
    };
    let (bugs, names) = try_join!(look("bugs"), look("misleading names"))?;
    let found: Vec<_> = [&bugs, &names]
        .into_iter()
        .flat_map(|answer| &answer.output.findings)
        .collect();
    let verdict = step(
        &claude,
        source,
        format!(
            "Check each finding against the file and keep only the true ones:\n{}",
            serde_json::to_string_pretty(&found)?
        ),
    )
    .await?;

    for Finding { line, problem } in &verdict.output.findings {
        println!("{line}: {problem}");
    }

    let cost = bugs.cost_usd + names.cost_usd + verdict.cost_usd;

    println!(
        "{} of {} kept, {cost:.3} USD",
        verdict.output.findings.len(),
        found.len()
    );

    Ok(())
}

/// Claude gets no tools of its own here, only the one written in Rust.
async fn step(
    claude: &Claude,
    source: &Arc<str>,
    prompt: String,
) -> claude_agent::Result<Answer<Findings>> {
    let text = Arc::clone(source);
    let count = text.lines().count();
    let read = Tool::new(
        "read_lines",
        &format!("Reads lines of the file, which has {count} of them."),
        move |Lines { from, to }| {
            if from == 0 || from > to {
                return Err("`from` starts at 1 and is not after `to`".to_owned());
            }

            let lines = text.lines().enumerate().skip(from - 1).take(to - from + 1);
            let lines: Vec<_> = lines
                .map(|(index, line)| format!("{} {line}", index + 1))
                .collect();

            Ok(lines.join("\n"))
        },
    );

    claude
        .run(
            prompt,
            Options {
                model: Some("haiku".to_owned()),
                system_prompt: Some(SystemPrompt::Custom(
                    "You review source code.".to_owned(),
                )),
                builtin_tools: Some(vec![]),
                tools: vec![read],
                allowed_tools: vec!["mcp__host__read_lines".to_owned()],
                setting_sources: Some(vec![]),
                strict_mcp_config: true,
                persist_session: Some(false),
                max_turns: Some(20),
                ..Options::default()
            },
        )
        .await
}
