//! Made-up answers of Claude and what happened in the threads that exist from the start.

use std::time::Duration;

use git::LineCounts;
use thread::{Mode, ThreadStatus};
use transcript::{
    EditTexts, FileEdit, ItemContent, Outcome, ToolState, ToolUse, TurnEnd,
};

/// One step of an answer.
#[derive(Clone)]
// There are only a few of them.
#[expect(
    clippy::large_enum_variant,
    reason = "it is made once and moved a few times, a box would be one more allocation for each"
)]
pub enum Step {
    /// Claude is thinking, nothing is seen.
    Think(Duration),
    Text(String),
    /// As it is in the end, with the time it takes.
    Tool(ToolUse),
    Fail(&'static str),
}

/// A message with this word ends in an error, so that one can be tried.
const FAILING: &str = "fail";

const PASSED: &str = "test result: ok. 3 passed; 0 failed";

const OVERLOADED: &str = "API Error 529: the service is overloaded.";

const PLAN: &str = "This is a **simulated** plan, Claude is not running.

1. Find the blocks with the language `mermaid` in an answer.
2. Draw them with `mermaid::render` and keep the source for copying.
3. Test an answer that ends in the middle of a diagram.

Switch the mode to Auto and tell me to go on.";

const ANSWER: &str = "Done. This is a **simulated** answer, Claude is not running.

The chat showed a diagram as plain code, now it is drawn:

```rust
if block.language == \"mermaid\" && block.is_closed {
    return diagram(mermaid::render(&block.text, options)?);
}
```

- A block that is still being written stays as code.
- The tests of the chat pass.

The preview draws with the same crate, so both look the same.";

/// The answer to a message of the user.
pub fn answer(text: &str, mode: Mode) -> Vec<Step> {
    let mut steps = vec![
        Step::Think(Duration::from_millis(800)),
        Step::Text("I will look at the code first.".into()),
        Step::Tool(grep()),
    ];
    if text.to_lowercase().contains(FAILING) {
        steps.push(Step::Fail(OVERLOADED));
        return steps;
    }
    steps.push(Step::Tool(read()));
    if mode == Mode::Plan {
        steps.push(Step::Text(PLAN.into()));
        return steps;
    }
    steps.extend([
        Step::Text("A diagram ends up as plain code, I will draw it.".into()),
        Step::Tool(edit()),
        Step::Tool(test()),
        Step::Text(ANSWER.into()),
    ]);
    steps
}

/// The answer after a refused permission.
pub(crate) fn after_rejection() -> Vec<Step> {
    vec![
        Step::Think(Duration::from_millis(500)),
        Step::Text("All right, I will not do it. What should I do instead?".into()),
    ]
}

/// What has already happened in a thread and what is still to come, by its state.
pub(crate) fn seeded(
    title: &str,
    status: ThreadStatus,
) -> (Vec<ItemContent>, Vec<Step>) {
    let mut items = vec![
        ItemContent::User(title.to_string()),
        ItemContent::Assistant("I will look at the code first.".into()),
        ItemContent::Tool(grep()),
        ItemContent::Tool(read()),
    ];
    let mut rest = Vec::new();
    match status {
        ThreadStatus::Idle => {
            items.push(ItemContent::Tool(test()));
            items.push(ItemContent::Assistant(
                "Done. **The cause is in `crates/markdown`**, the tests pass."
                    .into(),
            ));
            items.push(end(Outcome::Done, Duration::from_secs(80), Vec::new()));
        }
        // A command long enough to open the working thread at leisure and stop it.
        ThreadStatus::Working => rest.extend([
            Step::Tool(tool(
                "Bash",
                "cargo test --workspace",
                "text",
                PASSED,
                5 * 60 * 1000,
            )),
            Step::Text(ANSWER.into()),
        ]),
        ThreadStatus::Waiting => {
            items.push(ItemContent::Assistant(
                "The chat does not know the language of the block. I will run the tests.".into(),
            ));
            rest.extend([Step::Tool(test()), Step::Text(ANSWER.into())]);
        }
        ThreadStatus::Failed => {
            items.push(ItemContent::Error(OVERLOADED.into()));
            items.push(end(Outcome::Failed, Duration::from_secs(20), Vec::new()));
        }
    }
    (items, rest)
}

/// The end of a turn. Its price grows with its time.
pub(crate) fn end(
    outcome: Outcome,
    elapsed: Duration,
    edits: Vec<FileEdit>,
) -> ItemContent {
    ItemContent::TurnEnd(TurnEnd {
        outcome,
        elapsed: Some(elapsed),
        cost_usd: Some(elapsed.as_secs_f64() * 0.004),
        edits,
    })
}

pub(crate) fn tool(
    name: &str,
    subject: &str,
    language: &str,
    output: &str,
    millis: u64,
) -> ToolUse {
    ToolUse {
        name: name.into(),
        subject: subject.into(),
        input: subject.into(),
        state: ToolState::Done,
        output: Some(output.into()),
        language: language.into(),
        elapsed: Some(Duration::from_millis(millis)),
        edit: None,
    }
}

const BEFORE: &str = "fn code_block(block: &Block) -> impl View {
    // TODO: draw mermaid
    code(&block.text, &block.language)
}
";

const AFTER: &str = "fn code_block(block: &Block) -> impl View {
    if block.language == \"mermaid\" && block.is_closed {
        return diagram(mermaid::render(&block.text, options)?);
    }
    code(&block.text, &block.language)
}
";

fn grep() -> ToolUse {
    tool(
        "Grep",
        "mermaid in crates/agent_ui",
        "text",
        "crates/agent_ui/src/message.rs\n  41:  // TODO: draw mermaid",
        600,
    )
}

fn read() -> ToolUse {
    tool(
        "Read",
        "crates/agent_ui/src/message.rs",
        "rust",
        "fn code_block(block: &Block) -> impl View {\n    // TODO: draw mermaid\n    code(&block.text, &block.language)\n}",
        400,
    )
}

fn edit() -> ToolUse {
    let path = "crates/agent_ui/src/message.rs";
    ToolUse {
        edit: Some(FileEdit {
            path: path.into(),
            is_new: false,
            lines: Some(LineCounts {
                added: 3,
                removed: 1,
            }),
            texts: Some(EditTexts {
                before: BEFORE.into(),
                after: AFTER.into(),
            }),
        }),
        ..tool("Edit", path, "text", "The file has been updated.", 500)
    }
}

fn test() -> ToolUse {
    tool(
        "Bash",
        "cargo test -p agent_ui message",
        "text",
        PASSED,
        2500,
    )
}
