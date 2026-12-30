# The workspace's crates

Aigent's code is a Cargo workspace of the crates in `crates/`. The window is over the real `backend`, which grows by the phases of the
[plan](plan.md): what it does not offer yet, the window does not show. The old window, which was in
Floem, and all its crates are in the git tag `floem-final`: `git show floem-final:crates/workbench/src/workbench.rs`.

## The crate map

This is how the code is divided today. The division goes from layers to the parts of the application,
and what it goes to, with the rules, is in [architecture.md](architecture.md) (in Czech). `domain`,
`app_state`, `backend`, `mock_backend` and `file_view` go away on the way.

"Internal deps" are the workspace crates a crate names in its manifest.

| Crate | Job | Internal deps |
| --- | --- | --- |
| `release_channel` | The name of the build: stable, nightly, debug. | none |
| `meta` | The version and the name of the application. | `release_channel` |
| `paths` | The home folder of the application, `~/.aigent` or that of `AIGENT_HOME`, and what lies in it. | `fs` |
| `http_client` | Requests to the web, with a proxy server. | none |
| `encoding` | Places in a text between UTF-8 and the UTF-16 of language servers. | none |
| `rpc` | The messages between the app, the proxy and the plugins. | none |
| `buffer` | An open file on the side of the proxy: its text, a safe save, what is on disk. | `fs`, `rpc` |
| `pty` | The processes of the terminals: the thread that reads and writes each, how far the output may be ahead of its reader, the end of all that runs in one, and what the system says of them. | `rpc` |
| `plugin_host` | Plugins, the language servers and debug adapters they start, and the end of those that no open file needs. | `buffer`, `encoding`, `fs`, `http_client`, `meta`, `paths`, `process`, `rpc` |
| `keeper` | A thread that ends what nobody needs for some time, such as an idle proxy or a session of Claude. | none |
| `proxy` | The backend of a folder, on a thread of its own: files, git, search, plugins, terminals. `worktrees` lists, makes and removes those of a repository on the thread that asks. | `buffer`, `encoding`, `fs`, `paths`, `plugin_host`, `process`, `pty`, `rpc` |
| `root` | The proxies of folders: one for each folder that is used, started with the first question and ended some time after nobody needs it. Who listens hears what each says by itself. It goes away with `proxy`. | `fs`, `keeper`, `process`, `proxy`, `rpc` |
| `claude_agent` | Claude Code: conversations, steps with a typed output, tools of the application. The program in TypeScript that it carries inside is in `claude_agent/`. | `fs`, `paths`, `process` |
| `language` | The table of languages, the only one: how a file is recognised, its comments, indent, brackets, and where its grammar is. gpui-kit draws the colours and does the edits. | none |
| `grammars` | The grammars that are not compiled in gpui-kit: the download of their release, their libraries, and their queries with the names of the kit. | `fs`, `http_client`, `language`, `process` |
| `workspace` | A part of the application: `Workspaces` is the list of the codebases that the user works in, in their order, with what can be done with it. `Store` keeps it: `LocalStore` in the database. Which one is in sight decides the window. | `db`, `diagnostics`, `events`, `fs`, `loadable` |
| `project` | A part of the application: `Projects` has the projects of the workspace in sight, the long-lived contexts of the work in it. `Store` keeps them: `LocalStore` in the database, by the main folder of the workspace. | `db`, `diagnostics`, `events`, `fs`, `loadable` |
| `worktree` | A part of the application: `Worktrees` has the worktrees of the workspace in sight, the folders where projects are worked on, and their removal. `Store` makes and removes them: `LocalStore` by git, with the project of each in the database. A `Tenant` is who works in them: it can object to a removal, and leaves before it. | `db`, `diagnostics`, `events`, `fs`, `git`, `loadable`, `process`, `project`, `proxy`, `root`, `rpc`, `workspace` |
| `transcript` | What was said and done in a conversation of Claude Code, as items: messages, tools, subagents and the ends of turns. `Reader` makes them of the messages, the same way of a live conversation and of a stored one. It knows what a tool has changed in a file, puts the edits of a turn together and makes a patch of them. Threads and the agents of workflows read it. No GPUI. | `claude_agent`, `diagnostics`, `fs`, `git` |
| `record` | The records that programs and agents have found out, each of a kind with a JSON Schema in a file of the user. `Records` follows the schemas, makes a view of each and writes the records, all of a write or none. `Queries` reads for one page and lets its SQL only read, and only what is not private. It has no state of the window: pages and workflows are its readers. | `db`, `diagnostics`, `fs`, `project`, `workspace` |
| `page` | A part of the application: `Pages` has the page that is open and those that an agent gets. A page is a template in MDX read to a tree, its queries, and what they make of it: `Content` for the window, Markdown for an agent. A `Library` has the templates of a folder, remembers which of their pages have something to show, and says which can be others after a change. `Source` answers the window: `LocalPages` over the files and the records, by a thread that hears of their changes. How to write a template: [pages.md](pages.md). | `db`, `diagnostics`, `events`, `fs`, `loadable`, `project`, `record`, `workspace` |
| `settings` | A part of the application: `Preferences` is what the user has set and what holds now, with a change of one setting and the mistakes in the files. `Files` keeps them: `LocalFiles` reads `settings.toml` and `keymap.toml`, watches them and writes a setting between the others. The table of all settings. How they are written: [settings.md](settings.md). | `diagnostics`, `events`, `fs` |
| `fs` | Files on the disk, the only way to them: the functions of `std::fs` with the path in each error (`fs-err`), the write of a whole file in the place of the old one, and the watch of folders. | none |
| `fuzzy` | How well a word matches a text, with the places of its letters. | none |
| `process` | The environment for the programs that Aigent starts, which is that of the login shell of the user, and the only way to start one. It is asked for in the background, and who needs it waits for it. | none |
| `loadable` | A value that is being loaded, is here, or has failed (`Loadable`), and a list with what could not be read (`Listing`). The error is that of who loads. | none |
| `domain` | The model of the window that no part of the application has yet: open files. The trait `Backend`, behind which these data are. No GPUI. | `diagnostics`, `events`, `git`, `language`, `loadable`, `lsp`, `project`, `record`, `transcript`, `workspace`, `worktree` |
| `diagnostics` | The log of a run and the journal of problems, and the binary `errors`, which prints it. `Call` writes down a call of any part, `note` an action of the user. No GPUI. | `fs`, `paths` |
| `events` | One says something, and all who listen hear it: the events of a part. | none |
| `git` | A part of the application: `Changes` is the state of git in the folder that the tools work over, with staging, the commit and throwing away, `Diff` is one diff that somebody looks at. Both ask `Repositories`, which is `LocalRepositories` over the proxies. | `diagnostics`, `events`, `loadable`, `root`, `rpc` |
| `mock_backend` | `Backend` over a made-up world in memory: for the tests of the window and for `task preview`, never for the application. Workflows are checked as the engine does it, their runs are played. The files of its workspaces are in `data/`. | `app_state`, `domain`, `events`, `explorer`, `git`, `language`, `loadable`, `lsp`, `page`, `project`, `record`, `root`, `rpc`, `search`, `settings`, `taskfile`, `terminal`, `thread`, `transcript`, `workflow`, `workspace`, `worktree` |
| `db` | The one SQLite database: one thread that writes, a connection for each read, the history of the tables, a value of JSON under a key, and who hears that a view of pages has other rows. Each part of the application asks for its own tables. | `diagnostics` |
| `thread` | A part of the application: conversations with Claude Code. `Threads` has those of the workspace in sight, the open one as Claude goes on in it, and the messages that are being written. It asks `Conversations`, which are `LocalConversations`: the list and what was said are read from the files of Claude Code, one `Claude` has a session for each open thread and ends those that nobody needs, and what Claude Code does not know (the project, unread, drafts, options, queues) is in the database. Claude reads the pages of the workspace by its tools. `place` says where a thread belongs. | `claude_agent`, `db`, `diagnostics`, `events`, `git`, `keeper`, `loadable`, `page`, `process`, `project`, `proxy`, `settings`, `transcript`, `workspace`, `worktree` |
| `workflow` | A part of the application: workflows as data and their runs. `Workflows` has those of the workspace in sight with their runs as they go on, and each `Draft` that is being written. It asks `Engine`, which is `LocalEngine`: the check with the joints of the schemas, the bricks `agent` and `fetch`, and the threads of this process that carry out the steps and write each down. `Checker` is the check without the engine. How to write one: [workflows.md](workflows.md). | `claude_agent`, `db`, `diagnostics`, `events`, `fs`, `http_client`, `loadable`, `page`, `project`, `record`, `transcript`, `workspace`, `worktree` |
| `backend` | `Backend` over real data: the state of the window, the open files with their saves and their copies that the language servers see, by the answers of the proxies from `root`. The grammars for colours, when it is given them. It also puts the parts together that stand on one database. | `db`, `domain`, `fs`, `git`, `grammars`, `language`, `loadable`, `lsp`, `page`, `paths`, `process`, `project`, `record`, `root`, `rpc`, `settings`, `thread`, `workflow`, `workspace`, `worktree` |
| `math` | A formula as SVG. | none |
| `mermaid` | A diagram as SVG. | none |
| `lsp` | A part of the application: what the language servers know of the code. `Servers` has the problems and the works of the folder in sight, `Symbols` what the palette finds, `Places` the list of where a name is used. They ask a `Host`, which is `LocalHost`: the servers in the proxy of each folder. `LanguageServers` are the questions about one open document, whose `LocalQuestions` go through the queue of its changes. No type of the protocol leaves the crate. | `diagnostics`, `events`, `explorer`, `fuzzy`, `loadable`, `root`, `rpc`, `search` |
| `document` | An open file, which can ask to be saved some time after the last letter: the editor of the kit with its text, the copy of the text in the backend told of each change, the save and the changes of the file by other programs, the diagnostics of the servers moved with the text, what the servers offer in the editor (completion, hover, definition and the others), the edits that they want, the formatting, also before a save, the marks of lines that the last commit does not have, the language with its rules and grammar given to the kit, and the limits of large files. | `domain`, `encoding`, `fuzzy`, `git`, `language`, `lsp` |
| `explorer` | A part of the application: `Explorer` is the folder that the tools work over, with when its files are others. `Files` reads one folder or some lines of a file: `LocalFiles` asks the proxies. | `diagnostics`, `events`, `fs`, `loadable`, `proxy`, `root`, `rpc` |
| `terminal` | A part of the application: `Terminals` are all that are open, with the one of each workspace the user was in last and how they stood, `Terminal` is one of them with its screen by `alacritty_terminal`, its output taken over in the background, and how it ended. `Shells` starts their programs: `LocalShells` over the proxies, `FakeShell` runs nothing (`test-support`). | `diagnostics`, `domain`, `process`, `pty`, `root`, `rpc` |
| `search` | A part of the application: `Contents` is the search for a text and what it has found, which runs only while somebody sees it, `Names` finds files by the letters of their paths over a list that is read again after a change. `Searcher` is what they need of the files: `LocalSearcher` asks the proxies. | `diagnostics`, `events`, `fuzzy`, `loadable`, `root`, `rpc` |
| `taskfile` | A part of the application: `Taskfile` has the tasks of the folder that the tools work over. `Tasks` lists them: `LocalTasks` asks the program `task`. They run in a terminal. | `diagnostics`, `loadable`, `process` |
| `app_state` | The state of the window, all its actions, the open files, the edits over more files that a language server wants, over which folder the language servers and the search are seen and where what they have found leads, the question before unsaved files are closed or a working Claude or a program in a terminal or a run of a workflow ends or a worktree goes, the folder that the tools work over, which diffs are open, which thread is in the panel and where the others belong, over what a workflow runs next, the terminals of all workspaces, the grammars that files need, and the layout that comes back after a restart. | `diagnostics`, `document`, `domain`, `explorer`, `git`, `language`, `loadable`, `lsp`, `page`, `project`, `search`, `settings`, `taskfile`, `terminal`, `thread`, `transcript`, `workflow`, `workspace`, `worktree` |
| `ui` | What the pages share: numbers, states, errors, forms, tools, the look by the settings with its themes, the icons of files as assets over those of the kit, the list of matches in files, and Markdown with diagrams, formulas and alerts. | `app_state`, `diagnostics`, `git`, `language`, `loadable`, `math`, `mermaid`, `search`, `settings`, `thread`, `workflow` |
| `git_view` | The panel with the changes, the message and the commit. | `app_state`, `git`, `loadable`, `ui` |
| `search_view` | The panel with the search in files: the field with its switches, how far the search is, and the list of matches. | `app_state`, `search`, `ui` |
| `sidebar` | The left panel: the workspace, its projects, worktrees and runs, and the tools (Explorer, Search, Changes, Places, Pages, Workflows). | `app_state`, `diagnostics`, `domain`, `explorer`, `fuzzy`, `git_view`, `loadable`, `lsp_view`, `page`, `project_view`, `search`, `search_view`, `thread`, `ui`, `workflow` |
| `overview` | The page of a workspace, with the worktrees that are in no project. | `app_state`, `domain`, `loadable`, `project_view`, `thread`, `ui`, `workflow` |
| `project_view` | The page of a project, its forms and the row of a worktree. | `app_state`, `domain`, `loadable`, `page`, `project`, `thread`, `ui`, `worktree` |
| `workflow_view` | The page of a workflow: the graph of steps, the Observatory, what a step gave, the detail of an agent. The editor of a workflow with a form made from a JSON Schema, and the form that starts a run and says its price. | `app_state`, `domain`, `loadable`, `record`, `ui`, `workflow` |
| `page_view` | A page of `page` drawn: its text, tables, lists, details and problems. What has not changed stays as the user left it. | `page`, `record`, `ui` |
| `lsp_view` | What the language servers say: the page of problems, with those in the code by files, of which only the rows in sight are drawn, and those of the application from the journal, and the panel with the list of places, such as references. | `app_state`, `diagnostics`, `lsp`, `ui` |
| `thread_view` | The conversation with Claude: the list of its items, tools and their output, the files that a turn has changed, what Claude asks about, the queue, the composer with the options of Claude. | `app_state`, `git`, `loadable`, `thread`, `transcript`, `ui` |
| `file_view` | The editor of a file, and above it what is wrong between the text and the disk, or that the file is too large. | `app_state`, `document`, `language`, `settings`, `ui` |
| `diff_view` | The changes of a file, or of all of them, against the last commit, and what Claude has changed in a file by one call or turn. The diff follows the file and keeps its place. | `app_state`, `document`, `git`, `language`, `loadable`, `ui` |
| `terminal_view` | The terminals in the bottom panel: tabs and splits by the dock of the kit, the drawing of a screen, keys, the mouse. | `app_state`, `domain`, `settings`, `terminal`, `ui` |
| `settings_view` | The page of the settings, drawn by the kit from the table in `settings`, and the list of commands with their keys. | `app_state`, `domain`, `settings`, `ui` |
| `workbench` | The window: its bars, panels and tabs put together, actions, the keys of the kit, the default ones and those of the user, the menu of macOS, the palette. | `app_state`, `diff_view`, `document`, `domain`, `file_view`, `git`, `language`, `loadable`, `lsp`, `lsp_view`, `overview`, `page`, `page_view`, `project_view`, `search`, `settings`, `settings_view`, `sidebar`, `terminal_view`, `thread`, `thread_view`, `ui`, `workflow`, `workflow_view`, `worktree` |
| `app` | The start of the application and the binary `aigent`: the log, the database, the environment of the login shell for which Claude waits, a notice of a panic, the window of a failed start, and the question before the system ends the application. | `app_state`, `backend`, `db`, `diagnostics`, `domain`, `explorer`, `git`, `grammars`, `loadable`, `lsp`, `meta`, `page`, `paths`, `process`, `search`, `settings`, `taskfile`, `terminal`, `thread`, `ui`, `workbench`, `workflow` |

`floem_rope` and `floem-editor-core` are plain data types from the repository of Floem, the rope and
its lines. They need nothing of the UI framework: `cargo tree --workspace -i floem` finds nothing.

`terminal` is a part as [architecture.md](architecture.md) has it, and `terminal_view` draws it in the
window. A terminal goes on while its tab is hidden or another workspace is shown, as `Terminals` holds
it and not the view. `app_state` only says when the bottom panel is seen and what would be lost.

`claude_agent` is two halves: the crate, and the program in TypeScript in the folder `claude_agent/`
of the root, which the crate carries inside. The version is in its `package.json`. The crate reads it
when it is built, refuses a program that is not of the sources, and one that says another version when
it starts. Each public item has its documentation (`missing_docs`) and no code is `unsafe`, which
its `lib.rs` says. Some of its dependencies are newer than those of the workspace
(`thiserror` 2, `zstd` 0.14). It builds only on macOS with Apple silicon, so the whole workspace does
too. How it works inside: [claude_agent/README.md](../claude_agent/README.md).

Only `thread` and `workflow` read it. `unused-export` still finds nothing in it: its tests and
examples use its whole API, and they count as readers.

## The rules

- A part of the application knows nothing of the window, and a `*_view` knows no other `*_view`. On
  the way up are the parts, `ui`, the views, `sidebar` with `overview`, `workbench` and `app`. The
  rule `crate-direction` of `cargo xtask lint` reads it from the names, in `xtask/src/direction.rs`.
- The name of a crate says why it exists. The rule `crate-name` refuses those that do not, such as
  `common` or `text_util`.
- GPUI comes only through `gpui_kit`, and its names are imported one by one. Another crate over GPUI would bring a version of
  it with types of its own; `task checks:lint:licenses` fails on a second version of `gpui`, and of
  `tracing-core`, whose logs would be lost.
- A crate that needs something from one above it takes it as a value, a function or a trait.
- Each manifest lists what the crate's own code uses, so a heavy dependency stays in the crates
  that need it.

## The checks and the reports

A crate is one whole: what its readers use together. It is split when another crate needs only a
part that nothing joins to the rest, and that part becomes a crate; the crates that put the
application together (`workbench`, `app`) read everything and are no reason to split. What only
one crate reads lies in that crate. The tool is `cargo xtask`, in `xtask/`.

What a machine can decide fails the commit hook:

| Rule | Task | What it says |
| --- | --- | --- |
| `unused-export` | `lint:structure` | A library's `pub` is for what another crate names. The rest is `pub(crate)`: the compiler then reports it when nothing uses it, which it cannot do for `pub`. Tests, binaries and doc examples count as readers. |
| `module-cycle` | `lint:structure` | No module joins a cycle: modules that need each other cannot be split into crates. |
| `button-tooltip` | `lint:structure` | A button says what it does when the pointer rests on it. A button is `Button::new`, `DropdownButton::new`, `Toggle::new` and what has `.role(Role::Button)`, its tooltip is `.tooltip…(…)` in the same chain of calls, also in the closure of a `.map(…)` or a `.when(…)`. |
| `other-system` | `lint:structure` | No `cfg` asks for the system (`target_os`, `target_family`, `unix`, `windows`). Aigent is for macOS; what cannot be built or tested there without a branch is in the baseline. |
| unused dependency | `lint:deps` | `cargo shear`: a dependency no code uses still makes the crate build again. |
| `crate-direction`, `crate-name` | `lint:structure` | See the rules above. |

- What was there before the rules is in `xtask/baseline.txt`. New findings fail, resolved lines
  are removed by the task, so the list only gets shorter. `task checks:lint:structure:fix -- --all` makes
  every unused export private.
- A folder `data` in a crate is no code of its own: `mock_backend` has sources of other projects there.
- The rules compare names and not what they resolve to. That takes seconds, and misses an unused
  export whose name is used elsewhere; it does not report one that is used.

What takes judgement is a report:

- `task crates:analyze [CRATE=name]` ranks the crates by how often they change times how long the
  build after that takes, and for one crate the splits that would have saved the most over the
  commits of the last year. *Above* means a crate that uses the rest: a change in it leaves the
  rest alone. *Below* means a crate the rest uses: it is left alone by changes of the rest.
- `task crates:exports [CRATE=name]` lists the exports that nothing joins to the rest of their
  crate, with where they belong.

## How to add a crate

1. `crates/<name>/Cargo.toml`: `name` in snake_case with no prefix; `version`, `edition`,
   `license`, `authors`, `rust-version` and `publish` as `{ workspace = true }`;
   `[lib] path = "src/<name>.rs"`. No `mod.rs` files.
2. Once another crate uses it, add `<name> = { path = "crates/<name>" }` to the "workspace member
   crates" block of the root `Cargo.toml`, in alphabetical order. Name sibling crates as
   `{ workspace = true }`. `cargo shear` fails on a line that no crate uses.
3. Add the crate to `OWN_CRATES` in `crates/diagnostics/src/diagnostics.rs`, or its log is written
   only from WARN on. A test there fails without it.
4. If the crate uses `toml` (the workspace asks for `*`), check that `Cargo.lock` gives it the
   version the other workspace crates have, not the older one a third-party crate needs.
5. Paths to `defaults/`, `icons/` and `extra/` in `include_str!`, `include_dir!` and
   `CARGO_MANIFEST_DIR` count from the file: from `crates/<name>/src/x.rs` the repository root
   is `../../..`.
