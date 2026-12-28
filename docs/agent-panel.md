# The Agent panel

The Agent panel is a chat with coding agents that work in the open workspace. It has several
threads, which run at once. A thread is a session of Claude Code: one that was started in the
terminal can be continued here and the other way round.

The panel speaks one protocol, the service `agent` of the [bridge](bridge-protocol.md). The bridge
is a process that runs the Claude Agent SDK. An agent that speaks the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP), such as `claude-agent-acp`, is put
behind the same protocol by an adapter, until the bridge does all it did.

## How the pieces connect

| Piece | Crate | Job |
| --- | --- | --- |
| The panel's views and model | `agent_ui` | Threads, header, transcript, input; `AgentPanelData` holds the state. Knows nothing about Aigent. |
| The panel in the window tab | `workbench` (`agent.rs`, `panel/agent_view.rs`) | `AgentData`: one model per window tab, the editor the message is written in, the keys. The view gives the panel Aigent's theme, Markdown and callbacks. |
| The way to the bridge | `workbench` (`bridge.rs`), `rpc`, `proxy` (`bridge.rs`), `bridge` | See [bridge-protocol.md](bridge-protocol.md). |

```mermaid
sequenceDiagram
    participant P as Agent panel (UI)
    participant X as proxy
    participant B as bridge

    Note over P: the message gets the focus
    P->>X: agent/new { cwd }
    X->>B: starts it, initialize, agent/new
    B-->>P: { thread, options }

    P->>B: agent/prompt
    loop the turn
        B-->>P: agent/update (text, tool calls, plan)
        B->>P: agent/permission
        P-->>B: the chosen option
    end
    B-->>P: agent/status idle, the answer to agent/prompt
```

An ACP agent has a longer way, all of which goes away with it:

| Piece | Crate | Job |
| --- | --- | --- |
| The adapter | `agent_ui` (`acp_backend.rs`) | Makes the sessions of the agent look like threads of the bridge. |
| The messages | `agent` | `AgentRequest` and `AgentEvent`: plain serializable data, carried by `ProxyNotification::AgentRequest` and `CoreNotification::AgentEvent`. |
| The owner of the agent | `proxy` (`agent.rs`) | `AgentHost`: one `agent::LocalBackend` per workspace. |
| The protocol | `acp` | The client: sessions, turns, permissions. The bridge uses its types. |

Details worth knowing:

- **The command is a setting, so the app sends it.** The proxy has no settings. It decides two
  things: the folder the process runs in (the workspace it has open, or the home directory without
  one) and what `~` in the program's path means.
- **Nothing blocks.** Events reach the model on the UI thread, in the order they happened.
- **The agent starts lazily:** when the message gets the focus (`AgentPanelData::focused`). The
  column is shown from the start, and until then it says "Not started" and no process runs. Showing,
  hiding or resizing the column starts nothing. A thread that has failed to start is started again
  only by the button Retry and by a message.
- **A message never waits for the user.** One that is sent before its thread is open is shown at
  once and sent when it is.
- **A stored thread is read without its agent** (`agent/load` with `start: false`). The next message
  starts it.
- **The last thread is there again after a restart.** It is offered with its title, and loaded when
  the message gets the focus or by the button Load Thread. Which thread was shown last in a project and
  which ones are unread is stored by Aigent (`AgentThreads`, the file `agent_threads` of the database),
  for all projects together. The threads of an ACP agent end with it, so nothing is stored of them.
- **A thread that was opened and not used is closed** when another one is shown, so it leaves no
  process behind.
- **After the bridge has ended** its threads say so and keep their transcripts. The next message
  starts the bridge, loads the thread and goes on. The history that comes with that is dropped: it is
  here already. An ACP agent forgets its sessions, so there a new thread is needed.
- **The processes stop with the workspace.** When the window tab closes, the proxy closes their
  input. One that has not left after a grace period is killed with its process group.
- **Files the agent changes** are picked up by the file watcher: an open file without unsaved
  changes shows the new text, one with unsaved changes is marked as changed on disk.
- **Logging.** What the processes write to their standard error is logged at WARN, and so are failed
  starts and crashes, which are shown in the panel. None of them is an ERROR, which is for faults of
  Aigent itself.

## Using the panel

The panel has a column of its own between the left panels and the centre, as high as the window's
workbench. The lightbulb button in the status bar shows and hides it, its right edge resizes it,
and these commands are in the palette:

| Command | What it does |
| --- | --- |
| Toggle Agent Focus | Shows the column and focuses the message; hides the column when the message has the focus. |
| Toggle Agent Visual | Shows or hides the column, as the button does. The focus stays in the editor. |
| Toggle Agent Maximized | Gives the agent the place of the centre and the focus, or takes the place back. |
| Agent: New Thread | Shows a new thread and focuses its message. The others go on. |
| Agent: New Thread With Account | Lists the accounts to start a new thread with. |
| Agent: Change Mode, Agent: Change Model, Agent: Change Effort | Lists the choices, as the buttons under the message do. |
| Agent: Show Threads | Lists the threads of the project, as a click on the title does. |
| Agent: Stop | Stops what the shown thread does. |

- In the message: Enter sends it, Shift+Enter breaks the line, Escape stops the turn that runs.
  Shift+Enter is the keymap `insert_new_line` with `when = "agent_focus"`; the condition
  `agent_focus` can be used for your own keymaps.
- Each thread has its own message, place in the transcript and state. The list says which ones work,
  wait for the user, have failed or ended unseen, and has the buttons to rename and archive one.
- When the agent asks for a permission, the buttons or the digits before their names decide. A plan
  is shown in full and approved the same way.
- A question of the agent is a card. A digit or a click picks an answer, and what is written as the
  message is an answer in your own words. Enter goes to the next question, and sends the answers when
  there are all of them.

## Writing a message

- **Files:** `@` lists the files and folders of the project. The arrows move, Tab or Enter takes one,
  Escape hides the list for that word. `@src/main.rs#L10-20` names lines and `@"with a space.txt"` a
  path with spaces. A name of something that is there is coloured, and goes to the agent as a
  `resource_link`; any other word with `@` stays a text. The transcript shows them as links.
- **Dropping a file or a folder** on the panel, from the file explorer or another application, names it
  at the caret. "Agent: Add File or Selection", also in the context menu of an editor, does it with the
  active file and the selected lines.
- **Images** are pasted or dropped (PNG, JPEG, GIF, WebP) and shown above the message, 20 at most. One
  over 3.75 MB or 8000 points a side is made smaller.
- **Commands:** `/` at the start lists the commands of the thread, with what they do and their
  arguments. They are known once an agent of the account has run; until then the list says so.
- **The queue:** a message sent while a turn runs waits above the message and is sent when the turn
  ends. It can be edited, moved, removed, or sent now, which cancels the turn. Each thread has its own,
  which goes on also when another thread is shown. After an error, a cancel or another end than a
  finished answer the queue waits for the user: "Send Queue" or the next message goes on with it.
- **The arrow up** in an empty message takes back the last message of the queue, or brings back the
  messages sent before.
- **Drafts:** what is written stays with its thread, also after a restart, and so does the queue, which
  then waits for the user. Images are not kept. They are in the file `agent_drafts` of the workspace in
  the database.
- **Links in messages** open: a file at its line (`src/main.rs:10`, `#L10`) in the editor, `http` in the
  browser, a page of the documentation (`/server/storage`) and a Markdown file in a tab of the pages.

| Command | What it does |
| --- | --- |
| Agent: Add File or Selection | Names the active file and the selected lines in the message. |
| Agent: Edit Queued Message | Takes the last message of the queue back, as the arrow up does. |
| Agent: Send Queued Message Now | Cancels the turn and sends the first message of the queue. |

## What a thread runs with

Under the message are the mode on the left, and the model, the effort, the use of the account and
Send on the right. A model without efforts has no button for them.

- **The choices** open over the end of the transcript, with their descriptions. The arrows move, Enter
  takes one, Escape or writing closes them. A choice is told to the agent at once, also while a turn
  runs (`agent/configure`).
- **Before the agent runs** (a new thread, a thread that was only read, one whose bridge has ended) the
  choice waits in the thread. A new thread starts with it, another one is told before its next
  message, which is not sent when the agent refuses. What can be chosen is taken from a thread of the
  same account; when there was none, opening the choices starts the agent.
- **A new agent of a thread** is told what was chosen for the one before.
- **Accounts** are the profiles of the bridge (`agent/profiles`). With more than one, the arrow next to the button `+` lists them and the header names the one of the thread. The account chosen last is the one
  of new threads, also after a restart (`AgentInfo` in the database).
- **What a new thread starts with** is set for each account in its profile, or in the settings of Claude
  Code. The panel does not remember the model, effort and mode of the last thread.
- **A system prompt of its own** is `systemPromptFile` of a profile; the bridge reads it.
- **The bar above the message** is the used part of the context window: it warns from 80 % and is red at
  100 %. The numbers show when it is pointed at.
- **The ring** is the weekly limit of the account, or the monthly limit of what it may spend. Pointed
  at, it tells all limits and when they reset. An account without limits (an API key) has the spend of
  the thread there. The numbers are asked for when an agent starts, after a turn (once a minute at
  most) and every five minutes, and never when it would start an agent.

An ACP agent has only its modes there, and they cannot be changed.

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
# What runs the agent: "bridge" or "acp". Empty, the default, is the bridge when bridge.command is
# set, else the program below.
backend = ""
# The ACP agent to start. A name is looked up in PATH; a path may start with ~.
command = "claude-agent-acp"
# Its arguments.
args = []

# Environment variables added to those Aigent has.
[agent.env]
# KEY = "VALUE"
```

The settings of the bridge are in [bridge-protocol.md](bridge-protocol.md). `agent.backend` and
`agent.command` are also in the Settings tab; `args` and `env` are edited in the settings file. A
workspace can have its own values in `.lapce/settings.toml`. A change of `backend` takes effect in a
new window tab, one of the rest the next time the agent is started.

The lookup in `PATH` uses the `PATH` of the proxy's process, changed by `agent.env` if that
sets it. An Aigent started from the macOS Dock has a short `PATH`: give `agent.command` the full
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

## The crate `agent_ui`

The modules depend on each other only downwards in these tables. The model needs no view and the
views do not know each other, so the parts of the panel can be changed side by side.

| Model | What it has |
| --- | --- |
| `panel` | `AgentPanelData`: which threads are open and which is shown, the requests to the bridge, the keys. The only one that sends. |
| `thread` | `ThreadData`: one thread as signals. Applies what its agent tells and asks: `update`, `status_changed`, `permission_asked`, `question_asked`. |
| `threads` | The lists of the threads of the projects, by the folder of any project, with unread ones. |
| `transcript` | The entries (`EntryKind`) and `Log`, which makes them grow. A subagent has a `Log` of its own in its tool call. |
| `compose`, `panel/compose` | What is being written: completion, sent messages brought back, drafts. |
| `panel/queue` | Sending, and the messages that wait. |
| `mention`, `message` | Files named in a text; a text with images. |
| `setup`, `panel/setup` | What a thread runs with: the choices, what waits for the agent, the accounts and their use. |
| `question` | What the user picked for the questions of the agent. |
| `backend`, `acp_backend` | The seam to the bridge, and the ACP agent behind it. |

| View (`view/`) | What it shows |
| --- | --- |
| `header`, `thread_menu` | The title, account and state; the list of threads. |
| `banner` | Why the thread cannot be talked to as it is. |
| `transcript` | The scrolled entries; `entry_view` picks the view of an entry. |
| `messages`, `tool_call`, `permission`, `question` | The kinds of entries. |
| `input_area` | The message with Send and Stop. |
| `toolbar`, `quota` | The row under the message: what the thread runs with, and the use of the account. |
| `picker` | The choices of one of them, over the transcript. |
| `suggestions` | The completion of the word at the caret, over the transcript. |
| `queue`, `images` | The messages that wait; the images of a message. |
| `context_bar` | The used part of the context window. |
| `column`, `rows` | The virtualized column of the transcript. |
| `default_input` | The inputs for a host that gives none, such as the example. |
| `context`, `parts` | What the views share: `Cx` with what the host injected, buttons and cards. |

Where the next features go:

- **How a run is shown** (folded turns, one-line commands, the bar of background tasks, diffs, going
  back to a message): `view/transcript.rs`, `view/tool_call.rs`, `view/messages.rs` and
  `transcript.rs`. A background task is a tool call with `_meta.background`, the id for `agent/rewind`
  is `UserEntry::message_id`.
- **Threads outside of the panel** are in the [Projects panel](projects.md). `AgentPanelData` has
  `list_threads`, `threads_of`, `open_thread`, `new_thread`, `rename_thread` and `archive_thread`. All
  but `new_thread` take the folder of any project. The panels of all window tabs share one `Threads`.

## Long threads

Only the entries near the viewport have views (`view/column.rs`). The height of an entry is known
once it was laid out, until then it is taken to be 80. `view/rows.rs` keeps the heights and says what
to lay out:

- The place of the transcript is its end, which it follows, or an entry and how much of it is above
  the viewport (`ScrollPlace`). It is kept in the thread, so switching back shows the same.
- When an entry above the viewport turns out to be higher or lower, the space before the first
  entry takes the difference. Nothing that shows moves, and the scroll of the user goes on.
- The last 20 views that left the neighbourhood of the viewport are kept hidden, and with them what is
  selected in them.
- A history is shown when it is complete, not entry by entry.

## Tests

- `cargo test -p agent_ui`: the model (`tests/setup.rs` for what a thread runs with, `tests/compose.rs` for writing) and the views without Aigent. The bridge is a recorder
  (`tests/common`): the test takes the requests and answers them. `tests/acp_backend.rs` runs the fake
  ACP agent.
- `cargo test -p acp -p agent -p bridge`: the clients.
- `cargo test -p rpc agent`, `cargo test -p proxy --lib agent`, `cargo test -p settings --lib
  agent`: the messages, the proxy's part and the settings.
- `cargo test -p lapce --features test-support --test app -- threads_`: threads in the headless app
  over the fake bridge, whose agent does what the prompt says (`bridge::fake_bridge::script`); with
  `agent_panel`, an ACP agent; with `layout_`, the column. The headless app's clock stands still, so
  a test that wants to see text while it streams moves the clock (`advance_clock`).

The tests never start the real bridge or a real agent.

## What it does not do yet

- **No diff view for the agent's edits.** "Open diff" on a tool call opens the file.
- **The agent reads and writes files itself.** It does not see unsaved changes of an open file.
- **No authentication flow.** An agent that needs a login has to be logged in outside Aigent.
- **Quitting Aigent does not wait for the agent.** Closing a window tab stops the processes as
  described above. When the whole application quits, which on Linux closing the last window
  does too, their input is closed the same way and a well-behaved one leaves; Aigent
  does not wait for that, and one that ignores the end of its input is not killed, because
  nothing is left to do it.
- **Images in an answer are not loaded**; those of the user's messages are drawn.
- **Queued messages cannot be reordered from the keyboard**, only with the buttons.
