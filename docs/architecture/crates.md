# The workspace's crates

Aigent's code is a Cargo workspace of the crates in `crates/`.

## The crate map

The code is divided by the parts of the application. The rules are in
[overview.md](overview.md), how the code is written in [code.md](code.md) (both in Czech).

"Internal deps" are the workspace crates a crate names in its manifest.

| Crate | Job | Internal deps |
| --- | --- | --- |
| `release_channel` | The name of the build: stable, nightly, debug. | none |
| `meta` | The version and the name of the application. | `release_channel` |
| `paths` | The home folder of the application, `~/.aigent` or that of `AIGENT_HOME`, and what lies in it. | `fs` |
| `http_client` | Requests to the web, with a proxy server. | none |
| `encoding` | Places in a text between UTF-8 and the UTF-16 of language servers. | none |
| `buffer` | An open file: `Buffer` with a safe save and what is on the disk (`DiskStamp`), `Text` that follows the edits and finds a lost one. `OpenFiles` has the texts of all open files for who has to see what is not saved yet: `document` fills it, `search` and `git` read it. | `fs` |
| `pty` | The programs of the terminals over `portable-pty`: the threads that read and write each and wait for its end, how far the output may be ahead of its reader, the end of all that runs in one, and what the system says of them. | none |
| `plugin` | A part of the application: the plugins of Lapce, which start the language servers. `Installed` has them for the window with the state of each. It asks a `Store`, which is `LocalPlugins`: what is installed, turned off and removed is one for all folders and holds after a restart, and a plugin that is missing for an opened file is installed from the repository of the settings (`index`, `install`). Each folder has a `PluginCatalog`, which starts a plugin with the first open file that it is for and ends it 2 minutes after the last one is closed. `wasi` runs its program in WASM, `volt` is its `volt.toml`. `lsp` knows it all only as `lsp::Plugins`. Only this crate has `wasmtime`. | `diagnostics`, `events`, `fs`, `lsp`, `paths`, `process` |
| `keeper` | A thread that ends what nobody needs for some time, such as the language servers of an idle folder or a session of Claude. | none |
| `claude_agent` | Claude Code: conversations, steps with a typed output, tools of the application. The program in TypeScript that it carries inside is in `sidecar/claude/`. | `fs`, `paths`, `process` |
| `language` | The table of languages, the only one: how a file is recognised, its comments, indent, brackets, and where its grammar is. gpui-kit draws the colours and does the edits. | none |
| `grammars` | The grammars that are not compiled in gpui-kit: the download of their release, their libraries, and their queries with the names of the kit. CSV and TSV are compiled here, the release does not have them. | `fs`, `http_client`, `language`, `process` |
| `workspace` | A part of the application: `Workspaces` is the list of the folders that the user works in, in their order, with what can be done with it. A worktree is a workspace too and stands right after its repository. What belongs to the repository, such as pages, workflows and runs, is of `Workspace::owner`. `Store` keeps it: `LocalStore` in the database. Which one is in sight decides the window. | `db`, `diagnostics`, `events`, `fs`, `loadable` |
| `project` | A part of the application: `Projects` has the projects of the workspace in sight, the large pieces of work in it. A project is a name, a description and the pages about it. `Store` keeps them: `LocalStore` in the database, by the main folder of the workspace. | `db`, `diagnostics`, `events`, `loadable` |
| `worktree` | A part of the application: `Worktrees` has the worktrees of the workspace in sight, open as a workspace or not, and their removal. It says of any folder which repository it is a worktree of. `Store` makes and removes them: `LocalStore` by git, and the database remembers the folders of those that are gone, for their threads. A `Tenant` is who works in them: it can object to a removal, and leaves before it. `repository` is what git has: it lists the worktrees of a repository, makes and removes them, on the thread that asks. The repository of the workspace in sight is watched by `git::Watch`. | `db`, `diagnostics`, `events`, `fs`, `git`, `loadable`, `process`, `workspace` |
| `transcript` | What was said and done in a conversation of Claude Code, as items: messages, tools, subagents and the ends of turns. `Reader` makes them of the messages, the same way of a live conversation and of a stored one. It knows what a tool has changed in a file, puts the edits of a turn together and makes a patch of them. Threads and the agents of workflows read it. No GPUI. | `claude_agent`, `diagnostics`, `fs`, `git` |
| `record` | The records that programs and agents have found out, each of a kind with a JSON Schema in a file of the user. `Records` follows the schemas, makes a view of each and writes the records, all of a write or none. `Queries` reads for one page and lets its SQL only read, and only what is not private. It has no state of the window: pages and workflows are its readers. | `db`, `diagnostics`, `fs`, `project`, `workspace` |
| `page` | A part of the application: `Pages` has the page that is open. A page is a template in MDX read to a tree, its queries, and what they make of it: `Content` for the window, Markdown for an agent. A `Library` has the templates of a folder, remembers which of their pages have something to show, and says which can be others after a change. `Source` answers the window: `LocalPages` over the files and the records, by a thread that hears of their changes. `Names` is how a page is called by Claude and by workflows. How to write a template: [pages.md](../products/pages.md). | `db`, `diagnostics`, `events`, `fs`, `loadable`, `project`, `record`, `workspace` |
| `settings` | A part of the application: `Preferences` is what the user has set and what holds now, with a change of one setting and the mistakes in the files. `Files` keeps them: `LocalFiles` reads `settings.toml` and `keymap.toml`, watches them and writes a setting between the others. The table of all settings, and the presets and profiles of Claude (`Preset`, `Profile`), which the window shows and only the file changes. How they are written: [settings.md](../products/settings.md). | `diagnostics`, `events`, `fs` |
| `fs` | Files on the disk, the only way to them: the functions of `std::fs` with the path in each error (`fs-err`), the write of a whole file in the place of the old one, and the watch of files and folders. `Watches` is one set of them: who subscribes for a path hears its changes until it drops the subscription, two subscribers of a folder share one watch of the system, a file in a folder that is watched with all below it has none of its own, and the watch ends with the last who needs it. `watch` is a set for one caller that needs only the paths. `Quiet` joins the reports of one thing and passes it on once they have ended. `plain` and `without_links` give a place one name. `LeftOut` says which files the user wants to see in no list. | none |
| `fuzzy` | How well a word matches a text, with the places of its letters. | none |
| `process` | The environment for the programs that Aigent starts, which is that of the login shell of the user, and the only way to start one. It is asked for in the background, and who needs it waits for it. | none |
| `loadable` | A value that is being loaded, is here, or has failed (`Loadable`), and a list with what could not be read (`Listing`). The error is that of who loads. | none |
| `diagnostics` | The log of a run and the journal of problems, and the binary `errors`, which prints it. `Call` writes down a call of any part, `note` an action of the user. No GPUI. | `fs`, `paths` |
| `events` | One says something, and all who listen hear it: the events of a part. | none |
| `git` | A part of the application: `Changes` is the state of git in the folder that the tools work over, with staging, the commit and throwing away, `Diff` is one diff that somebody looks at. Both ask `Repositories`, which are `LocalRepositories`: libgit2 reads, the program `git` changes, one change of a repository after another. The state of a folder in use is read again only after a report of its `Watch`. They say too which lines of an open file the last commit does not have. `WorkspaceRepository`, `run` and `Watch` are for `worktree`, which works with a repository too, `support` has repositories for the tests. | `buffer`, `diagnostics`, `events`, `fs`, `loadable`, `paths`, `process` |
| `fake_world` | `FakeWorld` is a made-up world in memory that implements what each part asks of the outside: for the tests of the window and for `task preview`, never for the application. Workflows are checked as the engine does it, their runs are played. `Plugins` has a plugin in each state. The files of its workspaces are in `data/`. | `document`, `events`, `explorer`, `git`, `language`, `loadable`, `lsp`, `page`, `plugin`, `project`, `record`, `search`, `settings`, `taskfile`, `terminal`, `thread`, `transcript`, `window`, `workflow`, `workspace`, `worktree` |
| `db` | The one SQLite database: one thread that writes, a connection for each read, the history of the tables, a value of JSON under a key, and who hears that a view of pages has other rows. Each part of the application asks for its own tables. | `diagnostics` |
| `thread` | A part of the application: conversations with Claude Code. `Threads` has those of each workspace, one of which is in sight, the open one as Claude goes on in it, and the messages that are being written. It asks `Conversations`, which are `LocalConversations`: the list and what was said are read from the files of Claude Code, one `Claude` for each folder of Claude Code that a profile names has a session for each open thread and ends those that nobody needs, a thread remembers its profile and folder, and what Claude Code does not know (unread, drafts, options, queues) is in the database. Claude reads the pages of the workspace and of its projects by its tools. A message goes after the turn, into it or after all work (`SendMode`), and `Queue` has the rules of when each one leaves, without Claude. A new thread starts with the default preset of its profile, `apply` chooses what a preset names and `selected_preset` says which one holds. `home` says in the tab of which workspace a thread is. | `claude_agent`, `db`, `diagnostics`, `events`, `git`, `keeper`, `loadable`, `page`, `process`, `project`, `settings`, `transcript`, `workspace`, `worktree` |
| `workflow` | A part of the application: workflows as data and their runs. `Workflows` has those of the workspace in sight with their runs as they go on, and each `Draft` that is being written. It asks `Engine`, which is `LocalEngine`: the check with the joints of the schemas, the bricks `agent` and `fetch`, the pages that a run is given, and the threads of this process that carry out the steps and write each down. A run works in the folder of a tab and has no project. `Checker` is the check without the engine. How to write one: [workflows.md](../products/workflows.md). | `claude_agent`, `db`, `diagnostics`, `events`, `fs`, `http_client`, `loadable`, `page`, `project`, `record`, `transcript`, `workspace`, `worktree` |
| `math` | A formula as SVG. | none |
| `mermaid` | A diagram as SVG. | none |
| `lsp` | A part of the application: what the language servers know of the code. `Servers` has the problems and the works of the folder in sight, `Symbols` what the palette finds, `Places` the list of where a name is used. They ask a `Host`, which is `LocalHost`. `LanguageServers` are the questions about one open document, whose `LocalQuestions` go through the queue of its changes. It has the servers too: `client` is one as a process, `psp` the messages with it, `host` what it is answered, `running` those that run for a folder with the files that they are told of, `folder` the thread of them. `ServedFolders` has the servers of all folders: they start with the first open document and end some time after the window has left the folder. A document that stays open there neither holds nor starts them, and asks for them once it is in sight again. A `ToldDocument` tells them of one document, and gives the whole text to those that start after others have ended. What they say by themselves is `Said`. Who gives them says the trait `Plugins`. The types of the protocol are only for `plugin`, none gets to the window. | `buffer`, `diagnostics`, `encoding`, `events`, `explorer`, `fs`, `fuzzy`, `keeper`, `loadable`, `meta`, `process`, `search` |
| `document` | A part of the application: the open files. `Documents` has all of them, saves them, gets the grammars of their languages and makes the edits of more files that a language server wants. Each is a `Document`: the editor of the kit with its text, told to the copy that the language servers see, the changes of the file by other programs, the diagnostics moved with the text, what the servers offer in the editor (completion, hover, definition and the others), the formatting, the marks of lines that the last commit does not have, and the limits of large files. It asks `Copies`, which are `LocalCopies`: each open file has a thread with a queue of its edits, saves and readings of the disk, so a save holds no other file up. It watches the file, puts its text into `OpenFiles` at once with an edit and tells the language servers. The marks they get from `git`. | `buffer`, `diagnostics`, `encoding`, `events`, `fs`, `fuzzy`, `git`, `grammars`, `language`, `loadable`, `lsp` |
| `explorer` | A part of the application: `Explorer` is the folder that the tools work over, with when its files are others. `Files` reads one folder or some lines of a file, and watches the folder that is worked over: `LocalFiles` does it over `fs` and tells of the changes that come together once. | `buffer`, `diagnostics`, `events`, `fs`, `loadable` |
| `terminal` | A part of the application: `Terminals` are all that are open, with the one of each workspace the user was in last and how they stood, `Terminal` is one of them with its last frame and how it ended. The emulator is the library of Ghostty (`libghostty-vt`) on a thread of its own: it takes a `Command`, reads the output, and gives a `Frame` once the last one was drawn. It finds the addresses and the files that a program has written and tells of a click on them, of the end of a command or a task with how long it ran, and of a notification that a program asks for. `Options` are its look and behaviour. `Shells` starts the programs: `LocalShells` over `pty`, with the integration of zsh from the installed Ghostty, `FakeShell` runs nothing (`test-support`). No drawing. | `diagnostics`, `process`, `pty`, `workspace` |
| `search` | A part of the application: `Contents` is the search for a text and what it has found, which runs only while somebody sees it, `Names` finds files by the letters of their paths over a list that is read again after a change. `Searcher` is what they need of the files: `LocalSearcher` walks the folder and searches on a thread of its own, an open file in its text in `OpenFiles`. | `buffer`, `diagnostics`, `events`, `fs`, `fuzzy`, `loadable` |
| `taskfile` | A part of the application: `Taskfile` has the tasks of the folder that the tools work over. `Tasks` lists them: `LocalTasks` asks the program `task`. They run in a terminal. | `diagnostics`, `loadable`, `process` |
| `window` | The state of the window and the actions of the user. A `Desk` is what is open in one workspace and where the user is in it: the one in sight is read from `WindowState`, the others are parked as they were left, with their documents open. It decides about the tabs, where a jump leads, over which folder the language servers and the search are seen, the question before unsaved files of any workspace are closed or a working Claude or a program in a terminal or a run of a workflow ends or a worktree goes, which diffs are open, which thread is in the panel and where the others belong, in which folder a workflow runs next, the terminals of all workspaces, and the layout that comes back after a restart, with the thread of each workspace. `Parts` is what it works over, the entities of the parts are joined here. `LocalParts` puts the real ones together over one database, the folders with the servers of `lsp` and the plugins of `plugin`, one `OpenFiles` and one `Watches`. | `buffer`, `db`, `diagnostics`, `document`, `explorer`, `fs`, `git`, `grammars`, `language`, `loadable`, `lsp`, `page`, `paths`, `plugin`, `process`, `project`, `record`, `search`, `settings`, `taskfile`, `terminal`, `thread`, `transcript`, `workflow`, `workspace`, `worktree` |
| `ui` | What the views share and what knows no part: numbers, errors, forms, code, the look by the settings with its themes, the icons of files as assets over those of the kit, the list of matches in files, and Markdown with diagrams, formulas and alerts. | `diagnostics`, `language`, `loadable`, `math`, `mermaid`, `search`, `settings` |
| `git_view` | The panel with the changes, the message and the commit. It knows nothing of the window, `workbench` joins them. | `git`, `loadable`, `ui` |
| `search_view` | The panel with the search in files: the field with its switches, how far the search is, and the list of matches. | `search`, `ui`, `window` |
| `sidebar` | The rail of icons at the left edge and the panel that one of them opens (Explorer, Search, Changes, References, Pages, Workflows). Pages is one tree: those of the workspace and below them each project, a folder with its pages, which can be made, renamed and archived there. | `diagnostics`, `explorer`, `fuzzy`, `loadable`, `lsp_view`, `page`, `project`, `search`, `search_view`, `ui`, `window`, `workspace` |
| `overview` | The page of a workspace: its folder and the last activity. | `loadable`, `thread_view`, `ui`, `window`, `workflow_view`, `workspace` |
| `workflow_view` | The page of a workflow: the graph of steps, the Observatory, what a step gave, the detail of an agent. The editor of a workflow with a form made from a JSON Schema, which chooses a page by a search, and the form that starts a run and says its price. The state of a run for lists elsewhere. | `loadable`, `page`, `record`, `ui`, `window`, `workflow` |
| `page_view` | A page of `page` drawn: its text, tables, lists, details and problems. What has not changed stays as the user left it. | `page`, `record`, `ui` |
| `lsp_view` | What the language servers say: the page of problems, with those in the code by files, of which only the rows in sight are drawn, and those of the application from the journal, and the panel with the list of places, such as references. | `diagnostics`, `lsp`, `ui`, `window` |
| `thread_view` | The conversation with Claude: the list of its items, which glides to its end while an answer is written (`glide.rs`), tools and their output, the files that a turn has changed, what Claude asks about, the queue with what each message waits for, the composer with the three ways to send and the options of Claude, as menus or as the presets of the user. The icon of its state for lists elsewhere. | `git`, `loadable`, `thread`, `transcript`, `ui`, `window` |
| `document_view` | The editor of a file, and above it what is wrong between the text and the disk, or that the file is too large. | `document`, `language`, `loadable`, `settings`, `ui`, `window` |
| `diff_view` | The changes of a file, or of all of them, against the last commit, and what Claude has changed in a file by one call or turn. The diff follows the file and keeps its place. | `document`, `git`, `language`, `loadable`, `ui`, `window` |
| `terminal_view` | The terminals in the bottom panel: tabs and splits by the dock of the kit, the drawing of a frame with lines, blocks and pictures, the colours for the display, keys, the mouse, the search. | `settings`, `terminal`, `ui`, `window`, `workspace` |
| `settings_view` | The page of the settings, drawn by the kit from the table in `settings`, the presets of Claude to look at, the plugins with what can be done with each, and the list of commands with their keys. | `language`, `plugin`, `settings`, `ui`, `window` |
| `workbench` | The window: its bars, panels and tabs put together, the rows with the tabs of workspaces and of threads, the menu that adds a folder or a worktree and the one that makes a thread under a profile, actions, the keys of the kit, the default ones and those of the user, the menu of macOS, the palette, the notifications of macOS. | `diff_view`, `document`, `document_view`, `git`, `git_view`, `language`, `loadable`, `lsp`, `lsp_view`, `overview`, `page`, `page_view`, `search`, `settings`, `settings_view`, `sidebar`, `terminal`, `terminal_view`, `thread`, `thread_view`, `ui`, `window`, `workflow`, `workflow_view`, `workspace`, `worktree` |
| `app` | The start of the application and the binary `aigent`: the log, the database, the environment of the login shell for which Claude waits, a notice of a panic, the window of a failed start, and the question before the system ends the application. | `db`, `diagnostics`, `grammars`, `loadable`, `meta`, `page`, `paths`, `process`, `settings`, `terminal`, `thread`, `ui`, `window`, `workbench` |

`floem_rope` is the rope from the repository of Floem, a plain data type. It needs nothing of the UI
framework: `cargo tree --workspace -i floem` finds nothing.

`terminal` is a part as [overview.md](overview.md) has it, and `terminal_view` draws it in the
window. A terminal goes on while its tab is hidden or another workspace is shown, as `Terminals` holds
it and not the view. The version of `libghostty-vt` is in `Cargo.toml` and that of its library in
`.githooks/scripts/ghostty-library.sh`, they are changed together. `window` only says when the bottom panel
is seen and what would be lost.

`claude_agent` is two halves: the crate, and the program in TypeScript in the folder `sidecar/claude/`
of the root, which the crate carries inside. The version is in its `package.json`. The crate reads it
when it is built, refuses a program that is not of the sources, and one that says another version when
it starts. Each public item has its documentation (`missing_docs`) and no code is `unsafe`, which
its `lib.rs` says. Some of its dependencies are newer than those of the workspace
(`thiserror` 2, `zstd` 0.14). It builds only on macOS with Apple silicon, so the whole workspace does
too. How it works inside: [sidecar/claude/README.md](../../sidecar/claude/README.md).

Only `transcript`, `thread` and `workflow` read it. `unused-export` still finds nothing in it: its tests and
examples use its whole API, and they count as readers.

## The rules

- A part of the application knows nothing of the window, and a `*_view` knows no other `*_view`. On
  the way up are the parts, `window`, the views over `ui`, `sidebar` with `overview`, `workbench` and
  `app`. What puts more parts together (`sidebar`, `overview`) takes a row or an icon from the view of the part. The
  rule `crate-direction` of `cargo xtask lint` reads it from the names, in `xtask/src/direction.rs`.
- The name of a crate says why it exists. The rule `crate-name` refuses those that do not, such as
  `common` or `text_util`.
- GPUI comes only through `gpui_kit`, and its names are imported one by one. Another crate over GPUI would bring a version of
  it with types of its own; `task licenses` fails on a second version of `gpui`, and of
  `tracing-core`, whose logs would be lost.
- A crate that needs something from one above it takes it as a value, a function or a trait.
- Each manifest lists what the crate's own code uses, so a heavy dependency stays in the crates
  that need it.

## The checks and the reports

A crate is one whole: what its readers use together. It is split when another crate needs only a
part that nothing joins to the rest, and that part becomes a crate; the crates that put the
application together (`workbench`, `app`) read everything and are no reason to split. What only
one crate reads lies in that crate. The tool is `cargo xtask`, in `xtask/`.

What a machine can decide fails a check. `structure` and `unused-deps` run in the commit hook, `coupling` is a part of
`task maintenance`:

| Rule | Task | What it says |
| --- | --- | --- |
| `unused-export` | `structure` | A library's `pub` is for what another crate names. The rest is `pub(crate)`: the compiler then reports it when nothing uses it, which it cannot do for `pub`. Tests, binaries and doc examples count as readers. |
| `module-cycle` | `structure` | No module joins a cycle: modules that need each other cannot be split into crates. |
| `button-tooltip` | `structure` | A button says what it does when the pointer rests on it. A button is `Button::new`, `DropdownButton::new`, `Toggle::new` and what has `.role(Role::Button)`, its tooltip is `.tooltip…(…)` in the same chain of calls, also in the closure of a `.map(…)` or a `.when(…)`. |
| `other-system` | `structure` | No `cfg` asks for the system (`target_os`, `target_family`, `unix`, `windows`). Aigent is for macOS; what cannot be built or tested there without a branch is in the baseline. |
| unused dependency | `unused-deps` | `cargo shear`: a dependency no code uses still makes the crate build again. |
| coupling | `coupling` | `cargo coupling`: the grade of the modules is no worse than C and no modules are in a circle. |
| `crate-direction`, `crate-name` | `structure` | See the rules above. |
| `rebuild-count` | `structure` | A change of a crate builds again no more crates of the workspace than `xtask/rebuilds.txt` says. A higher number fails and names the crates that are new, each with the dependency that has brought it. |

- What was there before the rules is in `xtask/baseline.txt`. New findings fail, resolved lines
  are removed by the task, so the list only gets shorter. `task structure -- --fix --all` makes
  every unused export private.
- `xtask/rebuilds.txt` has a line for each crate: the name, how many other crates build again after
  its change, and which. They are those that depend on it, directly or not, by a normal or a build
  dependency, which is what `cargo build` of the application follows. A dev-dependency does not
  count: a change builds again the tests of the crate that has it, not its library. The number only
  gets lower, and the task writes that itself. A new crate fails until
  `task structure -- --fix` adds its line, and with it the crate joins the lines of what it
  stands on. An old crate that a new one brings along still fails. `cargo xtask lint --bless` writes
  the file anew, for a dependency that is meant.
- A folder `data` in a crate is no code of its own: `fake_world` has sources of other projects there.
- The rules compare names and not what they resolve to. That takes seconds, and misses an unused
  export whose name is used elsewhere; it does not report one that is used.

Two of the rules need more words:

- **`button-tooltip` reads only buttons,** not each `on_click`. A row of a list or a card would have to have a tooltip
  that only repeats its text.
- **The grade of `coupling` is C, and it may only get better.** A project has C for a single serious finding, so a
  change for the worse is mostly seen by the circles, of which there may be none. What keeps it at C is meant to be so:
  - `loadable`, `diagnostics::calls` and `workspace::workspace` are words that all parts share. Each would otherwise
    write its own.
  - `window::local` puts the real parts together, and `workbench::terminals` has a line for each action of a terminal.
    Their dependencies are their work.
  - `window::window` is read by all panels that still depend on `window`. It gets better with each that does not.

  They are not turned off in `prelude_modules`, that list would only grow. The history of git is left out (`--no-git`),
  or the grade would change without a change of the code.

What takes judgement is a report:

- `task analyze [CRATE=name]` ranks the crates by how often they change times how long the
  build after that takes, and for one crate the splits that would have saved the most over the
  commits of the last year. *Above* means a crate that uses the rest: a change in it leaves the
  rest alone. *Below* means a crate the rest uses: it is left alone by changes of the rest.
- `cargo xtask exports [name]` lists the exports that nothing joins to the rest of their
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
4. Run `task structure -- --fix`: it adds the line of the crate to `xtask/rebuilds.txt`.
5. If the crate uses `toml` (the workspace asks for `*`), check that `Cargo.lock` gives it the
   version the other workspace crates have, not the older one a third-party crate needs.
6. Paths to `defaults/`, `icons/` and `assets/` in `include_str!`, `include_dir!` and
   `CARGO_MANIFEST_DIR` count from the file: from `crates/<name>/src/x.rs` the repository root
   is `../../..`.
