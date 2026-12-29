//! Made-up answers of Claude and what happened in the threads that exist from the start.

use std::time::Duration;

use domain::{MessageContent, Mode, ThreadStatus, Tool, ToolCall};

/// One step of an answer.
#[derive(Clone)]
pub enum Step {
    /// Claude is thinking, nothing is seen.
    Think(Duration),
    Text(String),
    Tool(ToolCall),
    Fail(&'static str),
}

/// A message with this word ends in an error, so that one can be tried.
const FAILING: &str = "fail";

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
) -> (Vec<MessageContent>, Vec<Step>) {
    let mut messages = vec![
        MessageContent::User(title.to_string()),
        MessageContent::Assistant("I will look at the code first.".into()),
        MessageContent::Tool(grep()),
        MessageContent::Tool(read()),
    ];
    let mut rest = Vec::new();
    match status {
        ThreadStatus::Idle => {
            messages.push(MessageContent::Tool(test()));
            messages.push(MessageContent::Assistant(
                "Done. **The cause is in `crates/markdown`**, the tests pass."
                    .into(),
            ));
        }
        // A command long enough to open the working thread at leisure and stop it.
        ThreadStatus::Working => rest.extend([
            Step::Tool(ToolCall {
                input: "cargo test --workspace".into(),
                elapsed: Duration::from_secs(5 * 60),
                ..test()
            }),
            Step::Text(ANSWER.into()),
        ]),
        ThreadStatus::Waiting => {
            messages.push(MessageContent::Assistant(
                "The chat does not know the language of the block. I will run the tests.".into(),
            ));
            rest.extend([Step::Tool(test()), Step::Text(ANSWER.into())]);
        }
        ThreadStatus::Failed => {
            messages.push(MessageContent::Error(OVERLOADED.into()))
        }
    }
    (messages, rest)
}

fn tool(
    tool: Tool,
    input: &str,
    language: &str,
    output: &str,
    millis: u64,
) -> ToolCall {
    ToolCall {
        tool,
        input: input.into(),
        output: Some(output.into()),
        is_error: false,
        language: language.into(),
        start: Duration::ZERO,
        elapsed: Duration::from_millis(millis),
    }
}

fn grep() -> ToolCall {
    tool(
        Tool::Grep,
        "mermaid in crates/agent_ui",
        "text",
        "crates/agent_ui/src/message.rs\n  41:  // TODO: draw mermaid",
        600,
    )
}

fn read() -> ToolCall {
    tool(
        Tool::Read,
        "crates/agent_ui/src/message.rs",
        "rust",
        "fn code_block(block: &Block) -> impl View {\n    // TODO: draw mermaid\n    code(&block.text, &block.language)\n}",
        400,
    )
}

fn edit() -> ToolCall {
    tool(
        Tool::Other,
        "Edit crates/agent_ui/src/message.rs",
        "diff",
        "-    // TODO: draw mermaid\n+    if block.language == \"mermaid\" && block.is_closed {\n+        return diagram(mermaid::render(&block.text, options)?);\n+    }",
        500,
    )
}

fn test() -> ToolCall {
    tool(
        Tool::Bash,
        "cargo test -p agent_ui message",
        "text",
        "test result: ok. 3 passed; 0 failed",
        2500,
    )
}
