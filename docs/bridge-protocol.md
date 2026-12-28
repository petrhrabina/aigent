# Bridge protocol

Aigent does in Rust everything Rust can do. The rest (the Claude Agent SDK, running MDX pages, the
workflows of Builders) is done by the bridge, a Bun process from the project
[builders](https://github.com/petrhrabina/builders), package `packages/bridge`.

This page is the contract of both sides. The messages in `crates/bridge/fixtures/*.json` are its
examples: the Rust types and the TypeScript types are both tested against them. Builders keeps a
copy of that folder in `assets/bridge/`. A change of the protocol starts here.

An example is `{ method, kind, from, params, result }`: `kind` is `request` or `notification`, `from`
is the side that sends it (`aigent` or `bridge`). `result` is only in a request, a refused one has
`error` instead (`error.json`). The name of a file is the method with a dot for the slash; a second
example of the same method adds a word (`agent.update.plan.json`).

## Transport

- One process per window tab. The proxy starts it with the command from `[bridge]` in the settings,
  in the folder of the workspace. It is started by the first request that needs it.
- JSON-RPC 2.0 over stdio, one message per line, UTF-8. Both sides send requests and notifications.
- Only protocol messages go to stdout. The log goes to stderr, Aigent logs each line as WARN.
- The process ends when its stdin closes. After a grace period it is killed with its process group.
- Unknown fields are ignored. An unknown method is answered with error `-32601`, an unknown
  notification, and one with other fields than here, is logged and dropped.
- Names of fields are camelCase. A time is a string in ISO 8601 in UTC. A path is absolute.
- A request may take as long as it needs, the side that answers keeps reading meanwhile.
- The notification `$/cancelRequest` `{ id }` takes back a request of the side that sends it. The
  other side need not answer it any more, and an answer that comes is ignored. The bridge takes
  back what it asked when nobody needs it, for example when the turn was cancelled. Aigent sends
  none.

## Start

`initialize` is the first request.

| Field of the request | Meaning |
| --- | --- |
| `protocolVersion` | `1` |
| `client` | `{ name, version }` |
| `workspace` | Absolute path of the project |

The response is `{ protocolVersion, server: { name, version }, services }`. `services` is a list of
the names below that the process offers for this workspace. Aigent hides what is not offered. When
the versions differ, Aigent stops the process and tells the user. No other request is sent before the
response.

## Errors

`{ code, message, data? }`. `message` is for the user. Codes of the protocol:

| Code | Meaning |
| --- | --- |
| `-32601` | Unknown method |
| `-32602` | Invalid parameters |
| `-32000` | The operation failed, `message` says why |
| `-32001` | The thread, page or run does not exist |
| `-32002` | The state does not allow it, for example a second run of a workflow, or a prompt while a turn of the thread runs |
| `-32003` | The user is not signed in |

## Service `agent`

A thread is a session of Claude Code. Its id is the session id of the SDK, so a thread started in the
terminal can be continued here and the other way round. Several threads run at once.

Requests from Aigent:

| Method | Parameters | Result |
| --- | --- | --- |
| `agent/threads` | `{ cwd, limit?, cursor? }` | `{ threads: Thread[], nextCursor? }`, newest first |
| `agent/new` | `{ cwd, profile?, model?, effort?, mode? }` | `{ thread, options: Options }` |
| `agent/load` | `{ cwd, thread, start? }` | `{ thread, options?: Options }`; the history arrives as `agent/update` before the response |
| `agent/prompt` | `{ thread, content: ContentBlock[] }` | `{ stopReason, usage? }` when the turn ends |
| `agent/cancel` | `{ thread }` | `{}`; the turn then ends with `stopReason: "cancelled"` |
| `agent/configure` | `{ thread, model?, effort?, mode? }` | `{ options: Options }` |
| `agent/rewind` | `{ thread, message }` | `{ thread }`; the messages from `message` on are forgotten, files stay. The thread may have a new id |
| `agent/stopTask` | `{ thread, task }` | `{}`; stops one background command or subagent |
| `agent/close` | `{ thread }` | `{}`; ends the process of the thread, the history stays |
| `agent/rename` | `{ cwd, thread, title }` | `{}` |
| `agent/archive` | `{ cwd, thread }` | `{}`; the thread leaves the list, its history stays |
| `agent/profiles` | `{}` | `{ profiles: [{ id, name }], default }` |
| `agent/usage` | `{ profile? }` | `{ windows: [{ kind, usedPercent, resetsAt?, used?, limit?, currency? }] }`, empty for an API key |

Requests from the bridge:

| Method | Parameters | Result |
| --- | --- | --- |
| `agent/permission` | `{ thread, toolCall, options, parent? }` | `{ outcome: "selected", optionId }` or `{ outcome: "cancelled" }` |
| `agent/question` | `{ thread, questions, parent? }` | `{ answers }` or `{ outcome: "cancelled" }` |

Notifications from the bridge:

| Method | Parameters |
| --- | --- |
| `agent/update` | `{ thread, update, parent? }`; `parent` is the tool call of the subagent the update comes from |
| `agent/status` | `{ thread, cwd, status, title?, updatedAt }` |
| `agent/options` | `{ thread, options: Options }` |

- `thread` in parameters and results is the id of a thread, a string.
- `Thread` is `{ id, title, cwd, updatedAt, status, profile? }`. `status` is `idle`, `working`, `waiting` (for the
  user) or `failed`. Whether a finished thread was read is known only by Aigent.
- `Options` is `{ models, model, efforts, effort, modes, mode, commands }`. A model, effort and mode is
  `{ id, name, description? }`, a command `{ name, description, argumentHint? }`. A model without
  efforts has `efforts: []` and no `effort`.
- `ContentBlock`, `toolCall`, the `options` of a permission and `update` have the shape of the Agent
  Client Protocol, version 1, `session/update` included (`sessionUpdate` names the kind). The panel
  draws text, images, `resource_link` and `diff`, and reads the updates `user_message_chunk`,
  `agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`, `plan` and
  `usage_update` (`bridge::session`); others are ignored. A user message carries its id in `_meta.messageId`, it is the `message` of
  `agent/rewind`. A background task is a tool call with `_meta.background: true`.
- `agent/load` with `start: false` only reads the history. The agent of the thread is started by the
  first `agent/prompt` or `agent/configure`, or by an `agent/rewind` to a later message than the
  first, and its options, which are not known before, come as `agent/options` before the answer. When
  the agent of the thread runs already, the answer of `agent/load` has its `options`.
- An agent that could not be started fails every request that waits for it with `-32000`. The thread
  stays open and the next request tries again.
- `agent/rewind` to the first message makes a new thread, whose agent is not started.
- `agent/stopTask` of a task that has ended is `-32002`.
- `agent/configure` without a setting only starts the agent and tells its options.
- An `agent/prompt` is echoed: each of its blocks comes back as a `user_message_chunk` with the
  `_meta.messageId` of the message, before anything else of the turn.
- `_meta` of a tool call has `toolName`, the name the agent knows the tool by (`Bash`, `Edit`). That
  of a background task has `background: true` and `toolCall`, the tool call that started it, which can
  be missing. A tool call without a `toolName` is no tool of the agent, such as "Conversation
  compaction". The `toolCall` of `agent/permission` has no `_meta`.
- Two messages of the agent with nothing between them are parted by a blank line, which is in the text
  of the second one's first `agent_message_chunk`.
- `parent` of a question is the tool call of the subagent that asks.
- The ids of the `options` of a permission say what happens: `allow`, `allow_always` (only where the
  agent can remember it) and `reject`. For a plan, a tool call of the kind `switch_mode`, they are
  `auto` and `default`, the mode to go on with, and `reject`, which goes on planning. `auto` is
  offered only when the model has it.
- The `kind` of a window of `agent/usage` is `five_hour`, `seven_day` or another one of the account.
  `monthly_cap` limits what is spent: it has `used`, `limit` and `currency`, and may have no
  `resetsAt`.
- `questions` has the shape of the input of the tool `AskUserQuestion`. `answers` is an object: the key
  is the text of the question, the value the label of the answer; more labels are joined by `, `.

## Service `docs`

The source of a page is `assets/docs/{route}.mdx` of the workspace, the result for agents is
`docs/{route}.md`. A route starts with a slash: `/server/storage`.

| Method | Parameters | Result |
| --- | --- | --- |
| `docs/pages` | `{}` | `{ pages: [{ route, title, description?, icon?, source, template? }] }` |
| `docs/render` | `{ route, audience }` | `{ page: Page }` |
| `docs/build` | `{}` | `{ written, problems: Problem[] }`; writes all pages to `docs/` |

- `audience` is `humans` or `agents`.
- `template` is the route of the source of a page made from a source with a parameter: `/tasks/[key]`.
- `written` is the number of files written.
- Notification `docs/changed` `{ routes, pagesChanged }`: these pages have a different result now,
  `pagesChanged` is `true` when the result of `docs/pages` is different too. The bridge watches the
  sources and the modules they import, and it writes the changed `.md` files itself. When a page has a
  problem, nothing is written.
- `Page` is `{ route, title, source, frontmatter, blocks: Block[], problems: Problem[] }`.
  `frontmatter` is an object. A page that cannot be built has no blocks and at least one problem.
- `Problem` is `{ source, line?, message }`.

Text in a block is Markdown. A cell and the text of an item are inline Markdown. Links to other pages
stay as routes (`/server#ports`).

| `type` | Fields |
| --- | --- |
| `markdown` | `text`: prose, headings, code, Mermaid, callouts |
| `table` | `columns: [{ align? }]`, `header?: Cell[]`, `rows: Cell[][]`, `footer?: Cell[]`; `Cell` is `{ text, colSpan?, align? }` |
| `list` | `ordered`, `start?`, `items: [{ text, blocks? }]` |
| `tree` | `root: Node`; `Node` is `{ name, note?, children? }`, a folder has `children` |
| `details` | `summary`, `open`, `blocks` |
| `chart` | `kind`: `bar` or `line`, `title?`, `unit?`, `labels: string[]`, `series: [{ name, values: number[] }]` |
| `action` | `label`, `method`, `params`, `confirm?`: a button that sends this request to the bridge |

- Aigent sends the `method` of an `action` only when the user clicks, after a question when there is
  `confirm`. Only methods of `workflow` and `docs` are allowed.
- An unknown `type` is shown as a note with its name, the rest of the page is drawn.
- `<Visibility for="humans">` and `<Visibility for="agents">` are resolved by the bridge, the result
  does not contain the other part.

## Service `workflow`

A run lives in the server of Builders and outlives the window. The bridge connects to it.

| Method | Parameters | Result |
| --- | --- | --- |
| `workflow/tasks` | `{ view }`: `current`, `backlog` or `archive` | `{ tasks: Task[] }` |
| `workflow/list` | `{}` | `{ workflows: [{ id, name, needsPreparation }] }` |
| `workflow/runs` | `{ task?, limit?, cursor? }` | `{ runs: Run[], nextCursor? }`, newest first, archived ones too |
| `workflow/run` | `{ run }` | `{ run: Run, steps: Step[] }` |
| `workflow/prepare` | `{ task }` | `{}` when the preparation has ended, an error when it failed |
| `workflow/start` | `{ workflow, task, model?, effort? }` | `{ run: Run }` |
| `workflow/cancel` | `{ run }` | `{}` when the run has ended |
| `workflow/archive` | `{ run }` | `{}` |
| `workflow/archiveTask` | `{ task }` | `{}`; the task leaves the board |
| `workflow/board` | `{ action: "sync" }` | `{}` when the board has been read anew |
| `workflow/drafts` | `{ run }` | `{ drafts: Draft[] }` |
| `workflow/approveDraft` | `{ run, draft, approved, message? }` | `{ draft: Draft }` |
| `workflow/sendDrafts` | `{ run, count? }` | `{ sent }`, the number of drafts sent; writes to the outside world |
| `workflow/saveExample` | `{ run, draft }` | `{}`; the comment is kept as an example of the team's voice for later runs |

Notifications from the bridge:

| Method | Parameters | When |
| --- | --- | --- |
| `workflow/changed` | `{ run: Run, step?: Step }` | A run or its step went on, a run was archived, a draft changed |
| `workflow/taskChanged` | `{ task: Task }` | A task is different, for example its preparation |
| `workflow/connection` | `{ connected, message? }` | After the first attempt to reach the server of Builders, and then on each change. `message` says what to do |

- `Task` is `{ key, title, state, url?, route, preparation, mergeRequest? }`, `route` is its page.
- `preparation` is `{ state, at?, error? }`, `state` is `none`, `running`, `ready` or `failed`. `at` is
  the start of a running one, otherwise the end of the last. `error` is also with `none` when a
  finished preparation does not count any more.
- `mergeRequest` is `{ url, state }`, `state` is `open`, `draft`, `merged` or `closed`.
- `Run` is `{ id, workflow, task, state, startedAt, finishedAt?, archivedAt?, costUsd?, route, error? }`.
  `id` is opaque text. `state` is `running`, `done`, `failed`, `cancelled` or `interrupted`. A run
  without `archivedAt` stands in the way of a new run of the same workflow and task.
- `Step` is `{ id, name, state, startedAt?, finishedAt?, costUsd?, error? }`, `state` is also `waiting`.
- `Draft` is `{ id, title, message, file?, line?, approved, sentAt? }`, `file` is a path from the root
  of the repository.
- `model` of `workflow/start` is `haiku`, `sonnet` or `opus`, `effort` is `low`, `medium`, `high`,
  `xhigh` or `max`. Without them each step of the workflow has its own.
- An empty `message` of `workflow/approveDraft` brings back the text of the agent.
- `count` of `workflow/sendDrafts` is the number the user confirmed. When there are more or fewer
  approved drafts by then, nothing is sent.
- `workflow/saveExample` keeps the current text of an approved draft, sent or not. A draft that is not
  approved is refused with `-32002`, an unknown one with `-32001`. It works only for the last run that
  is not archived. Saving the same text again changes nothing. Pages call it with an `action`.

## In Aigent

| Piece | Where | Job |
| --- | --- | --- |
| The messages | `crates/bridge`: `agent`, `docs`, `workflow`, `Initialize`, `Notification` | A request is a struct of its parameters. It implements `Method`, which has the name and the type of the result. |
| The process | `bridge::Client` | Starts the bridge for the first request, introduces Aigent, checks the version, and starts it again for the first request after it ended. |
| Its owner | `proxy` (`bridge.rs`) | One client per window tab, closed with it. It decides the folder and what `~` means. |
| The transport | `rpc` | `ProxyNotification::BridgeRequest` and `BridgeAnswer` go there, `CoreNotification::BridgeEvent` comes back. Answers, notifications and questions take one way, so they come in the order the bridge sent them. |
| The app's end | `workbench` (`bridge.rs`) | `BridgeData::request` sends a request and calls a function with the answer, `BridgeData::handle_event` gets the rest and hands it to the feature it is about. |
| The threads | `agent_ui` | The Agent panel, see [agent-panel.md](agent-panel.md). It answers what the bridge asks. |

The service `docs` is shown as [pages](pages.md). `BridgeData` keeps the services the bridge said it
offers until it ends.

A request of the bridge gets an id of Aigent's own (`Event::Asked`), which is never used twice, also
not after the bridge was started again; so a late answer reaches nobody it is not for. What the
bridge takes back is an `Event::Withdrawn`. When the bridge ends, what it asked is forgotten.

The command "Show Bridge Status" starts the bridge and shows its name, version and services. When the
bridge ends unexpectedly, the requests on their way fail and Aigent shows a message.

```toml
[bridge]
# The program to start. A name is looked up in PATH; a path may start with ~. Empty, which is the
# default, means that the bridge is not set up.
command = "bun"
# Its arguments; one may start with ~.
args = ["~/code/ade/builders/packages/bridge/src/main.ts"]

# Environment variables added to those Aigent has.
[bridge.env]
# KEY = "VALUE"
```

A change takes effect the next time the bridge is started. An application started from the macOS Dock
has a short `PATH`: give `command` the full path of the program there.

The other tests never start the real bridge. They run a fake one (`bridge::fake_bridge`, built as
`fake_bridge` and `lapce_fake_bridge` by the feature `test-support`) that answers with the examples,
or for `docs` from a file of the test (`--docs`).
With `--agent FILE` it has threads that can be talked to and are kept in the file; a prompt says what
the agent does (`+permission +chunks:3`), see `bridge::fake_bridge::script`.

The two sides together are tested by `task test:builders` (`crates/lapce/tests/app/builders.rs`):
the headless app over the real bridge, its Claude Agent SDK and its server, with stand-ins of
Builders for the program `claude`, Asana, GitLab and Git. It needs the folder of Builders, `../builders`
or `BUILDERS=PATH`, and runs neither in CI nor with the other tests. The real Claude cannot start in
it: `BRIDGE_CLAUDE` in `[bridge.env]` names the program the bridge starts instead.

The types can be checked against the real bridge and what it has. The check only reads and starts no
agent:

```sh
AIGENT_BRIDGE=~/code/ade/builders cargo test -p bridge --test real -- --ignored --nocapture
```
