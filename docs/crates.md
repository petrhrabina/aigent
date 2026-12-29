# The workspace's crates

Aigent's code is a Cargo workspace of the crates in `crates/`. The UI application used to be one
crate, `lapce`; it is split into layered crates so that a change to one part of the editor
rebuilds that part and what is above it, not the whole application.

## The crate map

A crate may depend on crates of its own layer and of the layers below, never on one above.
"Internal deps" are the workspace crates a crate names in its manifest.

| Crate | Layer | Job | Internal deps |
| --- | --- | --- | --- |
| `jsonrpc` | 0 backend | JSON-RPC with a child process over its standard streams: the process and its group, the pipes, the requests of both sides. | none |
| `acp` | 0 backend | The client of the Agent Client Protocol: sessions, turns, permissions and their types. | `jsonrpc` |
| `agent` | 0 backend | The coding agent without UI: the requests and events between the Agent panel and the owner of the agent (`AgentRequest`, `AgentEvent`), and `LocalBackend`, which runs the agent. See `docs/agent-panel.md`. | `acp` |
| `bridge` | 0 backend | The protocol between Aigent and the bridge, the process that runs what Rust cannot, and `Client`, which runs that process. See `docs/bridge-protocol.md`. | `acp`, `jsonrpc` |
| `rpc` | 0 backend | The messages between the app, the proxy and the plugins. | `agent`, `bridge` |
| `language` | 0 backend | Buffers, syntax, directories, build metadata. | `rpc` |
| `proxy` | 0 backend | The backend of a window tab, on a thread of its own: files, language servers, plugins, terminals, the agent, the bridge. | `acp`, `agent`, `bridge`, `language`, `rpc` |
| `app_types` | 1 foundation | Plain data the UI crates share: ids, panel kinds and positions, split enums, `Focus`, `DragContent`, editor locations, `DocContent`, the stored session types (`*Info`), workspaces, breakpoints, icon names, `HoverData`, the `tracing` and `Listener` re-exports, and `answer`, which logs a request to the proxy that got no answer. No views. | `language`, `rpc` |
| `text_util` | 1 foundation | Fuzzy matching (`fuzzy`) and snippets (`snippet`). No UI. | none |
| `find` | 1 foundation | The search state of an editor. | `language` |
| `settings` | 2 base UI | `LapceConfig`, colours, themes, icon themes, SVGs, the settings watcher. Was the `config` module. | `agent`, `app_types`, `bridge`, `language`, `proxy`, `rpc` |
| `command` | 2 base UI | `LapceCommand`, `CommandKind`, `LapceWorkbenchCommand`, `InternalCommand`, `WindowCommand`. | `app_types`, `language`, `rpc` |
| `keypress` | 2 base UI | Key presses, the keymaps, conditions, `KeyPressFocus`, with the keymap fixtures. | `app_types`, `command`, `language`, `settings` |
| `tip` | 2 base UI | Tooltips that add no view to the layout: `Tip::tip` notes what to show, `with_tips` at the root of a window follows the pointer. | none |
| `ui` | 2 base UI | Small shared widgets and styles: icon buttons, tooltip, checkbox, `focus_text`, `focus_target`, `keyed_stack`, `measure`, `pointer`, `viewport`, `wave`, `web_link`, `dispose_after_update`. | `app_types`, `command`, `rpc`, `settings`, `tip` |
| `completion` | 3 domain | The completion and inline completion lists. | `language`, `rpc`, `settings`, `text_util` |
| `terminal` | 3 domain | A terminal's screen (`RawTerminal`) and the events that update it. | `rpc` |
| `common` | 3 domain | `CommonData` and `WindowCommonData`: what the parts of a window tab share. | `app_types`, `command`, `completion`, `find`, `keypress`, `language`, `rpc`, `settings`, `terminal`, `ui` |
| `db` | 3 domain | What is stored between sessions (`LapceDb`). | `app_types`, `language`, `rpc` |
| `debugger` | 3 domain | Run and debug processes, DAP data. Was the `debug` module. | `app_types`, `command`, `common`, `rpc` |
| `editor` | 3 domain | `Doc`, `EditorData`, `Editors`, the editor views, diffs, diagnostics, text inputs. | `app_types`, `command`, `common`, `completion`, `db`, `find`, `keypress`, `language`, `rpc`, `settings`, `text_util`, `ui` |
| `agent_ui` | 3 domain | The Agent panel's model and views, written without the app: threads over the protocol of the bridge, with an adapter for an ACP agent. | `acp`, `agent`, `bridge`, `text_util`, `tip` |
| `markdown_view` | 3 domain | Markdown as floem views. | `markdown`, `math`, `mermaid`, `tip` |
| `terminal_view` | 3 domain | The terminals of a window tab, their data and views. | `app_types`, `command`, `common`, `debugger`, `editor`, `keypress`, `language`, `rpc`, `settings`, `terminal`, `ui` |
| `workflow_ui` | 3 domain | The Workflows panel: its model, which asks the bridge through the trait `Host`, and its views. See `docs/workflows-panel.md`. | `app_types`, `bridge`, `command`, `common`, `editor`, `keypress`, `language`, `settings`, `ui` |
| `workbench` | 4 shell | The window tab: main split, editor tabs, panels, palette, file explorer, source control, plugins, settings and keymap views, status and title bars, the Agent panel, the projects, the requests to the bridge, the proxy glue. | `acp`, `agent_ui`, `app_types`, `bridge`, `command`, `common`, `completion`, `db`, `debugger`, `editor`, `find`, `keypress`, `language`, `markdown`, `markdown_view`, `proxy`, `rpc`, `settings`, `terminal`, `terminal_view`, `text_util`, `ui`, `workflow_ui` |
| `lapce` | 5 app | `app.rs` (start-up, windows, the top-level views), `window.rs`, the app-level database methods, `test_support.rs`, the binary and the UI tests. | `workbench` and every crate `workbench` depends on |

## The rules

- A crate depends only on crates of its own layer or of a lower one. Only `lapce` depends on
  `workbench`.
- A unit test enforces both: `app::layering` in `crates/lapce/src/app/layering.rs` reads the
  manifests and fails when a crate depends on a higher layer, when a crate other than `lapce`
  depends on `workbench`, or when a workspace crate has no layer in its table.
- A lower crate that needs something from a higher one takes it as a value, a function or a
  trait. The examples in the code:
  - `InternalCommand::SaveScratchDoc` carries its `Doc` as `Rc<dyn Any>`; the window tab takes
    it back with `downcast`.
  - `TerminalPanelData::get_doc` is a function the window tab makes from its main split.
  - Methods of a low type that need a high type are extension traits where the high type is:
    `EditorTabChildExt`, `EditorTabInfoExt`, `EditorTabChildInfoExt`, `EditorInfoExt`,
    `DiffEditorInfoExt` (`workbench::editor_tab`), `SplitInfoExt`, `SplitContentInfoExt`
    (`workbench::main_split`), `EditorDataExt` (`workbench::editor_ext`), `LapceDbExt`
    (`lapce::db`), `CompletionDataExt`, `InlineCompletionItemExt`, `InlineCompletionDataExt`
    (`editor::completion_ext`).
- Each manifest lists what the crate's own code uses, so a heavy dependency stays in the crates
  that need it.
- Every workspace crate is in `DEBUG_LOGGED_CRATES` or `NOT_DEBUG_LOGGED_CRATES` in
  `crates/lapce/src/app/logging.rs`; a test checks it. A log line's target is the module path,
  so it starts with the crate's name.

## The checks and the reports

A crate is one whole: what its readers use together. It is split when another crate needs only a
part that nothing joins to the rest, and that part becomes a crate; the crates that put the
application together (`workbench`, `lapce`) read everything and are no reason to split. What only
one crate reads lies in that crate. The tool is `cargo xtask`, in `xtask/`.

What a machine can decide fails the commit hook and CI:

| Rule | Task | What it says |
| --- | --- | --- |
| `unused-export` | `lint:structure` | A library's `pub` is for what another crate names. The rest is `pub(crate)`: the compiler then reports it when nothing uses it, which it cannot do for `pub`. Tests, binaries and doc examples count as readers. |
| `module-cycle` | `lint:structure` | No module joins a cycle: modules that need each other cannot be split into crates. |
| `button-tooltip` | `lint:structure` | What is clicked says what it does when the pointer rests on it: `.does(…)` or `.tip(…)` in its chain of calls, or `tooltip_label(…)` around it. A view with another role, such as a row of a list or a link, needs none. |
| `other-system` | `lint:structure` | No `cfg` asks for the system (`target_os`, `target_family`, `unix`, `windows`). Aigent is for macOS; Linux is there for the tests in CI, which are to see the keys, labels and windows of macOS. What cannot be built or tested there without a branch is in the baseline. |
| unused dependency | `lint:deps` | `cargo shear`: a dependency no code uses still makes the crate build again. |
| layers | `test:unit` | See the rules above. |

- What was there before the rules is in `xtask/baseline.txt`. New findings fail, resolved lines
  are removed by the task, so the list only gets shorter. `task checks:lint:structure:fix -- --all` makes
  every unused export private.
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
2. Add `<name> = { path = "crates/<name>" }` to the "workspace member crates" block of the root
   `Cargo.toml`, in alphabetical order. Name sibling crates as `{ workspace = true }`.
3. Add the crate to `LAYERS` in `crates/lapce/src/app/layering.rs`, in the lowest layer above
   every workspace crate it depends on.
4. Add it to `DEBUG_LOGGED_CRATES` in `crates/lapce/src/app/logging.rs`, or to
   `NOT_DEBUG_LOGGED_CRATES` with the reason.
5. If the code has `#[cfg(feature = "test-support")]` items, give the crate a `test-support`
   feature and forward it from `lapce`'s.
6. If the crate uses `toml` (the workspace asks for `*`), check that `Cargo.lock` gives it the
   version the other workspace crates have, not the older one a third-party crate needs.
7. Paths to `defaults/`, `icons/` and `extra/` in `include_str!`, `include_dir!` and
   `CARGO_MANIFEST_DIR` count from the file: from `crates/<name>/src/x.rs` the repository root
   is `../../..`.

## Compatibility re-exports still in place

The moved modules and items are re-exported at their old paths, so the code that was not moved
and the UI tests compile unchanged. A later pass can point the users at the new paths and
remove them.

`crates/lapce/src/lapce.rs` re-exports, as `lapce::<old module>`:

- from `workbench`: `about`, `alert`, `code_action`, `code_lens`, `editor_container`,
  `editor_ext`, `editor_tab`, `file_explorer`, `global_search`, `keymap`, `main_split`,
  `palette`, `panel`, `plugin`, `proxy`, `rename`, `settings`, `source_control`, `status`,
  `title`, `window_tab`;
- from `editor`: `editor` (the crate), `diagnostics`, `doc`, `history`, `text_area`,
  `text_input`;
- from `ui`: `focus_target`, `focus_text`, `keyed_stack`, `measure`, `pointer`, `viewport`,
  `wave`, `web_link`;
- from `app_types`: `id`, `listener`, `lsp`, `tracing`;
- from `text_util`: `fuzzy`, `snippet`;
- whole crates: `command`, `completion`, `find`, `keypress`, `settings` as `config`,
  `debugger` as `debug`, `completion::inline_completion` as `inline_completion`.

Modules of `lapce` that only re-export, or re-export beside what stayed:

- `workspace`: `app_types::workspace::*`, `app_types::session::WorkspaceInfo`;
- `terminal`: `terminal::{event, raw}`, `terminal_view::{data, panel, tab, view}`;
- `db`: `db::*` (beside `LapceDbExt`);
- `hover`: `app_types::hover::{HoverData, hover_markdown}`;
- `window`: `app_types::window::{TabsInfo, WindowInfo}`, `common::WindowCommonData`;
- `app`: `app_types::window::{AppCommand, AppInfo}`, `ui::widgets::{clickable_icon,
  clickable_icon_base, clickable_icon_with_state, not_clickable_icon, scroll_handle_style,
  tooltip_label}`, `workbench::title::window_menu`;
- `test_support`: `editor::diagnostics::diagnostics_looked_at`.

Items re-exported at their old place inside the new crates:

- `settings::icon` is `app_types::icon`;
- `debugger::{LapceBreakpoint, RunDebugMode}`;
- `editor::location` is `app_types::editor_location`; `editor::EditorInfo`,
  `editor::diff::DiffEditorInfo`, `editor::doc::{DocContent, DocHistory, DocInfo,
  offset_within}`;
- `workbench::main_split::{SplitContentInfo, SplitInfo, SplitDirection, SplitMoveDirection,
  TabCloseKind, Editors, UnsavedText, dispose_after_update}`;
- `workbench::editor_tab::{EditorTabChild, EditorTabChildInfo, EditorTabInfo}`;
- `workbench::panel::{kind, position, style}`, `workbench::panel::data::{PanelInfo, PanelOrder,
  PanelSection, PanelSize, default_panel_order}`,
  `workbench::panel::document_symbol::{SymbolData, SymbolInformationItemData}`;
- `workbench::window_tab::{CommonData, DragContent, Focus}`, `workbench::alert::AlertButton`,
  `workbench::settings::checkbox`.

## What is still one piece

`workbench` is one crate, and 22 of its modules depend on each other in a cycle. `task
crates:analyze CRATE=workbench` lists them, what could be split off as it is, and what each split
would have saved. It is little: the crate compiles in about 8 seconds from nothing, and a change
of one file is built in 5 to 9 seconds. So it stays one crate, and the rule `module-cycle` keeps
the cycle from growing.

In `lapce`, `app.rs` still holds the top-level views of a window tab (the editor tab headers,
the split views, the palette, the completion, hover, code action and rename popups); they take
`WindowTabData` and could move to `workbench`.

## Markdown

Markdown is rendered by `markdown_view` (layer 3) from the block model of `markdown` (layer 1),
with diagrams by `mermaid` and formulas by `math` (both layer 1). `workbench::markdown_host` gives the views what they need
from the application; `workbench::markdown_preview` is the preview tab. The hover popup and the
plugin page render through the same views. See [markdown-preview.md](markdown-preview.md).

## Measured build times

`cargo build -p lapce` (dev profile, macOS, aarch64) after `touch` of one file, from an
up-to-date build. The file's content is unchanged, so the compiler reuses its incremental
results and most of the time goes to linking the binary.

Crates rebuilt:

| File touched | Before the split | After the split |
| --- | --- | --- |
| terminal `data.rs` | `lapce` | `terminal_view`, `workbench`, `lapce` |
| `config.rs` / `settings.rs` | `lapce` | `settings`, `ui`, `keypress`, `completion`, `common`, `debugger`, `editor`, `terminal_view`, `workbench`, `lapce` |
| `editor.rs` | `lapce` | `editor`, `terminal_view`, `workbench`, `lapce` |

Wall time. The first measurements were taken at different times, the second ones back to back
while other builds ran on the machine (load average 10 to 18), three runs each:

| File touched | Before, first | After, first | Before, loaded (3 runs) | After, loaded (3 runs) |
| --- | --- | --- | --- | --- |
| terminal `data.rs` | 5 s | 8 s | 9.9, 10.3, 9.4 s | 7.5, 9.7, 9.2 s |
| `config.rs` / `settings.rs` | 6 s | 8 s | 11.0, 9.8, 10.0 s | 42.9, 10.0, 12.0 s |
| `editor.rs` | 7 s | 8 s | 10.6, 9.8, 6.8 s | 24.8, 9.9, 10.1 s |

The two long first runs after the split came right after a branch switch. The split does not
shorten this build: the incremental compiler already kept a touch of the single crate to a few
seconds, and the crates above the touched one and the link are still redone. What the split
gives is the dependency structure: a crate of a low layer can be checked and tested alone
(`cargo test -p keypress`, `cargo check -p terminal_view`), and a change in `workbench` or
`lapce` no longer touches the crates below.
