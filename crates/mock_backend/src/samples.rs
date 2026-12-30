//! Whole conversations for the tests of the window, its preview and the measurement of its speed.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use git::LineCounts;
use transcript::{
    EditTexts, FileEdit, Item, ItemContent, ItemId, Outcome, Subagent, ToolState,
    ToolUse, TurnEnd,
};

use crate::conversation::{end, tool};

const RICH: &str = r"The answer has **all** that an answer can have, also a [link](https://example.com)
and `code` in a line.

## Table

| Crate | Layer | What it is for |
| --- | ---: | --- |
| `domain` | 1 | The model of the window |
| `backend` | 1 | Data of the *real* world |

- [x] done
- [ ] not yet
  1. inside

> [!WARNING]
> The proxy has to run.

```rust
fn total(items: &[u64]) -> u64 {
    items.iter().sum()
}
```

The sum is $\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$, it cost $5 and then $10.
A Vec<String> stays as it is and https://example.com is a link.

$$
E = mc^2
$$
";

const DIAGRAMS: &str = r"This is how it goes together:

```mermaid
flowchart LR
  claude[Claude] --> reader[Reader] --> items[Items] --> window[Window]
```

And this one is broken:

```mermaid
flowchart LR
  claude[Claude --> reader
```
";

fn items(
    contents: impl IntoIterator<Item = (String, ItemContent)>,
) -> Vec<Arc<Item>> {
    let contents = contents.into_iter().enumerate();
    contents
        .map(|(second, (id, content))| {
            Arc::new(Item {
                id: ItemId::new(id),
                time: Some(
                    SystemTime::UNIX_EPOCH + Duration::from_secs(second as u64),
                ),
                content,
            })
        })
        .collect()
}

fn answer(text: &str) -> ItemContent {
    ItemContent::Assistant(text.to_string())
}

fn lines(count: usize) -> String {
    (1..=count).fold(String::new(), |mut text, line| {
        writeln!(text, "test number_{line} ... ok")
            .expect("writing to a String does not fail");
        text
    })
}

/// Each kind of item in each of its states. The ids say what it is.
#[must_use]
pub fn every_item() -> Vec<Arc<Item>> {
    let search = tool("Grep", "fn render in crates", "text", "crates/a.rs:4", 300);
    let failed = ToolUse {
        state: ToolState::Failed,
        ..tool("Read", "/none.rs", "text", "File does not exist.", 10)
    };
    let stopped = ToolUse {
        state: ToolState::Stopped,
        output: None,
        ..tool("Bash", "sleep 60", "text", "", 4_000)
    };
    let ticket = ToolUse {
        input: "id: 1234\nfields: [\n  \"title\"\n]".to_string(),
        ..tool(
            "mcp__host__read_ticket",
            "1234",
            "text",
            "The total is wrong",
            80,
        )
    };
    let subagent = |state, report: Option<&str>, items| {
        ItemContent::Subagent(Subagent {
            name: "Explore".to_string(),
            task: "Find where the total is computed".to_string(),
            prompt: "Look for the function that computes the total.".to_string(),
            state,
            report: report.map(str::to_string),
            items,
        })
    };
    let inside = items(
        [
            ("inside-text", answer("I will search for it.")),
            ("inside-tool", ItemContent::Tool(search)),
        ]
        .map(|(id, content)| (id.to_string(), content)),
    );

    let contents = [
        (
            "user",
            ItemContent::User("Fix the total\nand show me how".into()),
        ),
        (
            "thinking",
            ItemContent::Thinking(
                "The total is a **sum**, so I look for it.".into(),
            ),
        ),
        ("answer-first", answer("I will look at the code first.")),
        (
            "subagent",
            subagent(ToolState::Done, Some("It is in `total.rs`."), inside),
        ),
        ("tool-failed", ItemContent::Tool(failed)),
        ("tool-ticket", ItemContent::Tool(ticket)),
        (
            "tool-long",
            ItemContent::Tool(tool(
                "Bash",
                "cargo test --workspace",
                "text",
                &lines(2_000),
                12_000,
            )),
        ),
        ("answer-rich", answer(RICH)),
        (
            "end",
            end(Outcome::Done, Duration::from_secs(95), Vec::new()),
        ),
        ("user-second", ItemContent::User("Draw it".into())),
        ("answer-diagrams", answer(DIAGRAMS)),
        // As it is in a stored conversation.
        (
            "end-second",
            ItemContent::TurnEnd(TurnEnd {
                outcome: Outcome::Done,
                elapsed: None,
                cost_usd: None,
                edits: Vec::new(),
            }),
        ),
        ("user-third", ItemContent::User("Run it again".into())),
        ("tool-stopped", ItemContent::Tool(stopped)),
        ("stopped", ItemContent::Stopped),
        (
            "end-third",
            end(Outcome::Stopped, Duration::from_secs(4), Vec::new()),
        ),
        ("user-fourth", ItemContent::User("Go on".into())),
        (
            "error",
            ItemContent::Error("API Error 529: the service is overloaded.".into()),
        ),
        (
            "end-fourth",
            end(Outcome::Failed, Duration::from_secs(2), Vec::new()),
        ),
    ];
    items(contents.map(|(id, content)| (id.to_string(), content)))
}

/// A turn that has changed seven files. One of them was too large for the conversation to have its text.
#[must_use]
pub fn edited_turn() -> Vec<Arc<Item>> {
    let path = |name: &str| format!("crates/total/src/{name}.rs");
    let edit = |name: &str, before: &str, after: &str, lines: (usize, usize)| {
        let (added, removed) = lines;
        FileEdit {
            path: path(name).into(),
            is_new: before.is_empty(),
            lines: Some(LineCounts { added, removed }),
            texts: Some(EditTexts {
                before: before.into(),
                after: after.into(),
            }),
        }
    };
    let mut edits = vec![
        edit(
            "total",
            "fn total(items: &[u64]) -> u64 {\n    items[1..].iter().sum()\n}\n",
            "fn total(items: &[u64]) -> u64 {\n    items.iter().sum()\n}\n",
            (1, 1),
        ),
        edit("tests", "", "#[test]\nfn all_items_count() {}\n", (2, 0)),
        FileEdit {
            path: path("generated").into(),
            is_new: false,
            lines: None,
            texts: None,
        },
    ];
    edits.extend(
        (1..=4)
            .map(|ix| edit(&format!("part_{ix}"), "old\n", "new\nnewer\n", (2, 1))),
    );
    let call = |edit: &FileEdit| {
        ItemContent::Tool(ToolUse {
            edit: Some(edit.clone()),
            ..tool("Edit", &edit.path.to_string_lossy(), "text", "Updated.", 40)
        })
    };
    let elapsed = Duration::from_secs(42);
    let contents = [
        ("user", ItemContent::User("Fix the total".into())),
        ("edit-total", call(&edits[0])),
        ("edit-tests", call(&edits[1])),
        (
            "answer",
            answer("The first item was left out, now it counts."),
        ),
        ("end", end(Outcome::Done, elapsed, edits)),
    ];
    items(contents.map(|(id, content)| (id.to_string(), content)))
}

/// `count` items by turns of ten: the message, short answers, tools with an output, and a long answer
/// with code and a table.
#[must_use]
pub fn long_conversation(count: usize) -> Vec<Arc<Item>> {
    let contents = (0..count).map(|ix| {
        let content = match ix % 10 {
            0 => {
                ItemContent::User(format!("Task number {ix}: go through the crate."))
            }
            1 => ItemContent::Thinking(format!("Step {ix} begins with the tests.")),
            2 | 5 => {
                answer(&format!("Part {ix} is **done**, I go on with `file_{ix}`."))
            }
            8 => answer(&long_answer(ix)),
            9 => end(Outcome::Done, Duration::from_secs(ix as u64), Vec::new()),
            _ => ItemContent::Tool(tool(
                "Bash",
                &format!("cargo test -p crate_{ix}"),
                "text",
                &lines(80),
                900,
            )),
        };
        (format!("item-{ix}"), content)
    });
    items(contents)
}

/// About 6 kB of Markdown.
#[must_use]
pub fn long_answer(seed: usize) -> String {
    let mut text = format!("# Result {seed}\n\n");
    for part in 0..4 {
        let sentence = "The reader takes one message after another and says which *items* are \
                        new, so the window draws only `those` again. ";
        let told = sentence.repeat(4);
        write!(text, "## Part {part}\n\n{told}\n\n")
            .expect("a String takes everything");
        text.push_str("```rust\n");
        for line in 0..14 {
            writeln!(
                text,
                "    let value_{line} = compute(&items[{line}], {seed})?; // step {part}"
            )
            .expect("a String takes everything");
        }
        text.push_str("```\n\n| Name | Count | Note |\n| --- | ---: | --- |\n");
        for row in 0..6 {
            let count = row * part;
            writeln!(text, "| row {row} | {count} | **note** {seed} |")
                .expect("a String takes everything");
        }
        text.push_str("\n- first\n- second with `code`\n\n");
    }
    text
}
