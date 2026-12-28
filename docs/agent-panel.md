# The Agent panel

The Agent panel is a chat with a coding agent that works in the open workspace. Aigent talks to
the agent over the [Agent Client Protocol](https://agentclientprotocol.com) (ACP): the agent is
a program Aigent starts, and the two exchange JSON lines over the program's standard input and
output. Any ACP agent works; the default is `claude-agent-acp`, the ACP adapter of Claude Code.

## How the pieces connect

| Piece | Crate | Job |
| --- | --- | --- |
| The panel's views and model | `agent_ui` | Header, transcript, input; `AgentPanelData` holds the state. Knows nothing about Aigent. |
| The panel in the window tab | `workbench` (`agent.rs`, `panel/agent_view.rs`) | `AgentData`: one model per window tab, the editor the message is written in, the keys. The view gives the panel Aigent's theme, Markdown and callbacks. |
| The messages | `agent` | `AgentRequest` (panel to agent) and `AgentEvent` (agent to panel): plain serializable data. |
| The transport | `rpc` | `ProxyNotification::AgentRequest` and `CoreNotification::AgentEvent` carry them between the app and the proxy. |
| The owner of the agent | `proxy` (`agent.rs`) | `AgentHost`: one `agent::LocalBackend` per workspace. It starts the agent's process and forwards its events. |
| The protocol | `acp` | The ACP client: sessions, turns, permissions. The process, its pipes and JSON-RPC are the crate `jsonrpc`'s. |

The agent's process belongs to the proxy, like a terminal's shell.

```mermaid
sequenceDiagram
    participant P as Agent panel (UI)
    participant R as rpc
    participant X as proxy (AgentHost)
    participant A as adapter process

    Note over P: the message is focused first
    P->>R: AgentRequest::Start { cwd, command }
    R->>X: ProxyNotification::AgentRequest
    X->>A: spawn in the workspace folder
    X->>A: initialize, session/new
    A-->>X: responses
    X-->>R: CoreNotification::AgentEvent
    R-->>P: Started, SessionCreated

    P->>R: AgentRequest::Prompt
    R->>X: ProxyNotification::AgentRequest
    X->>A: session/prompt
    loop the turn
        A-->>X: session/update (text, tool calls, plan)
        X-->>P: AgentEvent::Acp(SessionUpdate)
        A-->>X: session/request_permission
        X-->>P: AgentEvent::Acp(PermissionRequest)
        P->>X: AgentRequest::RespondPermission
        X->>A: the chosen option
    end
    A-->>X: stop reason
    X-->>P: AgentEvent::Acp(PromptFinished)

    Note over P: the window tab closes
    P->>X: ProxyNotification::Shutdown
    X->>A: close stdin, kill after a grace period
```

Details worth knowing:

- **The command is a setting, so the app sends it.** The proxy has no settings. The model asks
  for a start, `AgentData` adds the command from the settings to the request, and the proxy
  runs it. The proxy decides two things: the folder the agent runs in (the
  workspace it has open, or the home directory without one) and what `~` in the program's
  path means (the home directory).
- **Nothing blocks.** `LocalBackend` runs the agent on its own threads; the proxy's dispatcher
  only hands requests over. Events reach the model on the UI thread, in the order they
  happened, through the proxy's notification channel.
- **The agent starts lazily:** when the message gets the focus for the first time in a window
  tab (`AgentData::focused`). The column is shown from the start, and until then it says "Not
  started" and no process runs. Showing, hiding or resizing the column starts nothing. An agent
  that was stopped, has failed to start or has exited is started
  again only by the panel's Start, Retry or Restart button.
- **The agent stops with the workspace.** When the window tab closes, the proxy closes the
  agent's input. The agent leaves by itself; if it has not after a grace period, its whole
  process group is killed.
- **Files the agent changes** are picked up by the file watcher: an open file without unsaved
  changes shows the new text, one with unsaved changes is marked as changed on disk.
- **Logging.** What the agent writes to its standard error is logged at WARN. A program that
  cannot be started, a failed start and a crash of the agent are WARN too and are shown in the
  panel; none of them is an ERROR, which is for faults of Aigent itself.

## Using the panel

The panel has a column of its own between the left panels and the centre, as high as the window's
workbench. The lightbulb button in the status bar shows and hides it, its right edge resizes it,
and these commands are in the palette:

| Command | What it does |
| --- | --- |
| Toggle Agent Focus | Shows the column and focuses the message; hides the column when the message has the focus. |
| Toggle Agent Visual | Shows or hides the column, as the button does. The focus stays in the editor. |
| Toggle Agent Maximized | Gives the agent the place of the centre and the focus, or takes the place back. |
| Agent: New Thread | Starts a new conversation with an empty transcript. |
| Agent: Stop | Stops the turn that runs. |

In the message: Enter sends it, Shift+Enter breaks the line, Escape stops the turn that runs.
Shift+Enter is the keymap `insert_new_line` with `when = "agent_focus"`; the condition
`agent_focus` can be used for your own keymaps.

## The column

The window's columns are, from the left: the left panels (the File Explorer), the agent, the
centre (the editors over the bottom panels, which is the terminal) and the right panels (all the
others, hidden by default). `workbench::panel::columns::Columns::fit` divides the width:

- The agent's column is 480 wide until it is resized, and never narrower than 280. The centre
  keeps at least 300, the left and right panels at least 150 each.
- In a window without the space for all, the agent's column shrinks first, then the right panels,
  then the left ones. The widths the user set come back with the space.
- When the least widths do not fit, the agent's column gives way: it is hidden, and it takes the
  place of the centre while the message has the focus.
- A maximized agent hides the centre. It ends when the centre is used: when a tab is opened, or
  the focus goes to an editor or to a bottom panel. It is not stored.

Whether the column is shown and its width are stored for each workspace, with the sizes of the
panels (`PanelInfo`). What is stored has the version of the layout (`LAYOUT_VERSION`): a layout
stored by an older version is replaced by the default once, and the rest of the workspace, such
as the open files, is kept.

## Settings

```toml
[agent]
# The program to start. A name is looked up in PATH; a path may start with ~.
command = "claude-agent-acp"
# Its arguments.
args = []

# Environment variables added to those Aigent has.
[agent.env]
# KEY = "VALUE"
```

`agent.command` is also in the Settings tab; `args` and `env` are edited in the settings file.
A workspace can have its own values in `.lapce/settings.toml`. A change takes effect the next
time the agent is started (Restart, Retry, or a new window tab), not for one that runs.

The lookup in `PATH` uses the `PATH` of the proxy's process, changed by `agent.env` if that
sets it. A Aigent started from the macOS Dock has a short `PATH`: give `agent.command` the full
path of the program there, or set `PATH` in `agent.env`.

## Running against the real adapter

The adapter is built by the sibling project `~/code/ade/claude-acp`, into its `dist-bin`
folder.

- `task run -- ~/code/some-project` builds and starts Aigent with that folder first in `PATH`,
  so the default `agent.command` finds the adapter.
- Or set the command in the settings:

  ```toml
  [agent]
  command = "~/code/ade/claude-acp/dist-bin/claude-agent-acp"
  ```

Then open the panel with "Toggle Agent Focus". The real adapter uses your Claude account and
its quota. The tests never start it: they run a fake agent (`acp::fake_agent`, built as
`lapce_fake_agent` by the `test-support` feature of `lapce`) that answers by a script in the
prompt and talks to no service.

## Tests

- `cargo test -p acp -p agent -p agent_ui`: the protocol client, the backend and the panel
  without Aigent.
- `cargo test -p rpc agent`, `cargo test -p proxy --lib agent`, `cargo test -p settings --lib
  agent`: the messages, the proxy's part and the settings.
- `cargo test -p lapce --features test-support --test app -- agent_panel`: the panel in the
  headless app, in `crates/lapce/tests/app/agent.rs`; with `layout_`, the column, in
  `crates/lapce/tests/app/layout.rs`. The headless app's clock stands still,
  so a test that wants to see text while it streams moves the clock (`advance_clock`).

## What version 1 does not do

- **One agent and one conversation per window tab.** There is no list of threads and no
  history: a new thread drops the transcript, and closing the window tab ends the
  conversation. Sessions are not loaded again (`session/load`).
- **No diff view for the agent's edits.** "Open diff" on a tool call opens the file; the old
  and new text the agent sent are not shown side by side.
- **The agent reads and writes files itself.** Aigent offers the agent neither its buffers nor
  its terminals (the ACP `fs` and `terminal` capabilities), so the agent does not see unsaved
  changes of an open file.
- **No modes, models, slash commands or attachments.** The model keeps what the agent reports
  about them; the views do not show it. A prompt is plain text.
- **No authentication flow.** An agent that needs a login has to be logged in outside Aigent.
- **No restart on a changed setting**, and no way to stop the agent's process from the panel
  other than closing the window tab.
- **Quitting Aigent does not wait for the agent.** Closing a window tab stops the agent as
  described above. When the whole application quits, which on Linux closing the last window
  does too, the agent's input is closed the same way and a well-behaved agent leaves; Aigent
  does not wait for that, and one that ignores the end of its input is not killed, because
  nothing is left to do it.
- **Links in a message are not opened**, and images in a message are not loaded.
