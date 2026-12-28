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
| `-32002` | The state does not allow it, for example a second run of a workflow |
| `-32003` | The user is not signed in |

## Service `agent`

A thread is a session of Claude Code. Its id is the session id of the SDK, so a thread started in the
terminal can be continued here and the other way round. Several threads run at once.

Requests from Aigent:

| Method | Parameters | Result |
| --- | --- | --- |
| `agent/threads` | `{ cwd, limit?, cursor? }` | `{ threads: Thread[], nextCursor? }`, newest first |
| `agent/new` | `{ cwd, profile?, model?, effort?, mode? }` | `{ thread, options: Options }` |
| `agent/load` | `{ cwd, thread }` | `{ thread, options: Options }`; the history arrives as `agent/update` before the response |
| `agent/prompt` | `{ thread, content: ContentBlock[] }` | `{ stopReason, usage? }` when the turn ends |
| `agent/cancel` | `{ thread }` | `{}`; the turn then ends with `stopReason: "cancelled"` |
| `agent/configure` | `{ thread, model?, effort?, mode? }` | `{ options: Options }` |
| `agent/rewind` | `{ thread, message }` | `{ thread }`; the messages from `message` on are forgotten, files stay. The thread may have a new id |
| `agent/stopTask` | `{ thread, task }` | `{}`; stops one background command or subagent |
| `agent/close` | `{ thread }` | `{}`; ends the process of the thread, the history stays |
| `agent/rename` | `{ cwd, thread, title }` | `{}` |
| `agent/archive` | `{ cwd, thread }` | `{}`; the thread leaves the list, its history stays |
| `agent/profiles` | `{}` | `{ profiles: [{ id, name }], default }` |
| `agent/usage` | `{ profile? }` | `{ windows: [{ kind, usedPercent, resetsAt }] }`, empty for an API key |

Requests from the bridge:

| Method | Parameters | Result |
| --- | --- | --- |
| `agent/permission` | `{ thread, toolCall, options }` | `{ outcome: "selected", optionId }` or `{ outcome: "cancelled" }` |
| `agent/question` | `{ thread, questions }` | `{ answers }` or `{ outcome: "cancelled" }` |

Notifications from the bridge:

| Method | Parameters |
| --- | --- |
| `agent/update` | `{ thread, update, parent? }`; `parent` is the tool call of the subagent the update comes from |
| `agent/status` | `{ thread, cwd, status, title?, updatedAt }` |
| `agent/options` | `{ thread, options: Options }` |

- `thread` in parameters and results is the id of a thread, a string.
- `Thread` is `{ id, title, cwd, updatedAt, status }`. `status` is `idle`, `working`, `waiting` (for the
  user) or `failed`. Whether a finished thread was read is known only by Aigent.
- `Options` is `{ models, model, efforts, effort, modes, mode, commands }`. A model, effort and mode is
  `{ id, name, description? }`, a command `{ name, description, argumentHint? }`. A model without
  efforts has `efforts: []` and no `effort`.
- `ContentBlock`, `toolCall`, the `options` of a permission and `update` have the shape of the Agent
  Client Protocol, version 1, `session/update` included (`sessionUpdate` names the kind). The panel
  already draws them. A user message carries its id in `_meta.messageId`, it is the `message` of
  `agent/rewind`. A background task is a tool call with `_meta.background: true`.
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

## In Aigent

| Piece | Where | Job |
| --- | --- | --- |
| The messages | `crates/bridge`: `agent`, `docs`, `workflow`, `Initialize`, `Notification` | A request is a struct of its parameters. It implements `Method`, which has the name and the type of the result. |
| The process | `bridge::Client` | Starts the bridge for the first request, introduces Aigent, checks the version, and starts it again for the first request after it ended. |
| Its owner | `proxy` (`bridge.rs`) | One client per window tab, closed with it. It decides the folder and what `~` means. |
| The transport | `rpc` | `ProxyNotification::BridgeRequest` and `CoreNotification::BridgeEvent`. Answers and notifications take one way, so they come in the order the bridge sent them. |
| The app's end | `workbench` (`bridge.rs`) | `BridgeData::request` sends a request and calls a function with the answer, `BridgeData::handle_event` gets the notifications. |

The service `docs` is shown as [pages](pages.md). `BridgeData` keeps the services the bridge said it
offers until it ends.

The command "Show Bridge Status" starts the bridge and shows its name, version and services. Aigent
does not answer requests of the bridge yet and refuses them with `-32601`. When the bridge ends
unexpectedly, the requests on their way fail and Aigent shows a message.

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

The tests never start the real bridge. They run a fake one (`bridge::fake_bridge`, built as
`fake_bridge` and `lapce_fake_bridge` by the feature `test-support`) that answers with the examples,
or for `docs` from a file of the test (`--docs`).
