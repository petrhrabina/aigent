# The journal of errors

Every error is written as a line of JSON to a file of the day, with what is needed to find its cause:

| System | Folder |
| --- | --- |
| macOS | `$TMPDIR/aigent/`, a folder for temporary files that only the user can read |
| Linux | `/tmp/aigent/`, readable by the user alone |
| With `--profile-dir`, and in tests | `errors/` in the profile |

The file is `errors-2026-12-28.jsonl`. The last 14 days are kept, or less when the system empties its
folder for temporary files.

- **In Aigent:** the command "Open Error Log".
- **In a terminal:** `task errors` prints the errors of the last file in short, `task errors -- 3` the
  third from the end whole.

## What is an error

| `kind` | What it is |
| --- | --- |
| `shown` | A message of an error or a warning in the window, and a failure of the agent. Messages of language servers and plugins are among them. |
| `log` | What is logged at ERROR, by Aigent or by a plugin. |
| `panic` | A panic. Its backtrace is in the crash file, which the message names. |

The same error again within 10 seconds is only counted: `repeated_before` of the next one.

## What a line has

| Field | What it tells |
| --- | --- |
| `time`, `message`, `title`, `target`, `at`, `thread` | What, when, and where in the code. |
| `actions` | The last 40 things the user did, with the time: commands, keys with a command, presses with the views under them, files and folders that were opened. The error is often the end of this list. |
| `log` | The last 60 lines of the log, each cut to 400 bytes. |
| `state` | All windows: size, tabs with their folder, panels, splits, open files with the caret, focus, agent, terminals, messages. |
| `state_from` | It is there when the windows did not answer in 2 seconds, or after a panic. The state is then an older one. |

Keys that write text are not among the actions, and of a text that is not saved the state has only the
length. A line of the log can quote a file, as it does in the log itself: read a line before you give it
to anyone.

## From an error to its fix

1. Find the line, and in `actions` and `state` what led to it.
2. Write a test that does the same and fails: a UI test in `crates/lapce/tests/app`, or a unit test.
3. Mend the code until the test passes. The test stays, so the error does not come back.

## How it works

`lapce::app::errors` is a part of the log. It keeps the last actions, which are logged with the target
`aigent::action`, and the last lines. For an error a thread asks the UI thread for the state
(`lapce::app::state`) and writes the line. What the user is shown is logged with the target
`aigent::shown`. A new kind of action or message needs only such an event:

```rust
tracing::debug!(target: "aigent::action", "open {path}");
tracing::warn!(target: "aigent::shown", title = "Agent", "{message}");
```
