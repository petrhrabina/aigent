# The workspace's crates

Aigent's code is a Cargo workspace of the crates in `crates/` and of `claude-agent` in `sidecar/crate`. Now it holds only the backend: the
window is being rewritten from Floem to gpui-kit, see the [plan](plan.md). The old window and all its
crates are in the git tag `floem-final`: `git show floem-final:crates/workbench/src/workbench.rs`.

## The crate map

A crate may depend on crates of its own layer and of the layers below, never on one above. A change
of one part then rebuilds that part and what is above it, not the whole application.
"Internal deps" are the workspace crates a crate names in its manifest.

| Crate | Layer | Job | Internal deps |
| --- | --- | --- | --- |
| `release_channel` | 0 backend | The name of the build: stable, nightly, debug. | none |
| `meta` | 0 backend | The version and the name of the application. | `release_channel` |
| `paths` | 0 backend | The home folder of the application, `~/.aigent` or that of `AIGENT_HOME`, and what lies in it. | none |
| `http_client` | 0 backend | Requests to the web, with a proxy server, and a mode without a network. | none |
| `encoding` | 0 backend | Places in a text between UTF-8 and the UTF-16 of language servers. | none |
| `rpc` | 0 backend | The messages between the app, the proxy and the plugins. | none |
| `buffer` | 0 backend | An open file on the side of the proxy: its text, a safe save, what is on disk. | `encoding`, `rpc` |
| `pty` | 0 backend | The process of a terminal. | `rpc` |
| `plugin_host` | 0 backend | Plugins, the language servers and debug adapters they start. | `buffer`, `encoding`, `http_client`, `meta`, `paths`, `rpc` |
| `proxy` | 0 backend | The backend of a folder, on a thread of its own: files, git, search, plugins, terminals. | `buffer`, `paths`, `plugin_host`, `pty`, `rpc` |
| `claude-agent` | 0 backend | Claude Code: conversations, steps with a typed output, tools of the application. In `sidecar/crate`, with a program in TypeScript inside. | none |
| `language` | 0 backend | The table of languages, grammars and syntax. | `paths`, `rpc` |
| `app_types` | 1 foundation | What the UI crates share: the open folder, an answer of a language server as Markdown, `answer`, which logs a request to the proxy that got no answer. No views. | `rpc` |
| `text_util` | 1 foundation | Fuzzy matching (`fuzzy`) and snippets (`snippet`). | none |
| `math` | 1 foundation | A formula as SVG. | none |
| `mermaid` | 1 foundation | A diagram as SVG. | none |
| `settings` | 2 base UI | `LapceConfig`: the default settings, the user's file over them, saving a change, the watcher of the file. No themes and no icons, those are of gpui-kit. | `app_types`, `paths`, `rpc` |
| `terminal` | 3 domain | A terminal's screen (`RawTerminal`) and the events that update it. | `rpc` |

`floem_rope` and `floem-editor-core` are plain data types from the repository of Floem, the rope and
its lines. They need nothing of the UI framework: `cargo tree --workspace -i floem` finds nothing.

`claude-agent` was a project of its own and keeps a few habits: its name has a dash, its lints are
stricter (`missing_docs`, `clippy::pedantic`, a warning fails `task sidecar:checks:clippy`), its
dependencies name their versions themselves, and some are newer than those of the workspace
(`thiserror` 2, `zstd` 0.14). It builds only on macOS with Apple silicon, so the whole workspace does
too. How it works inside: [sidecar/README.md](../sidecar/README.md).

It has no reader in the application yet, and `unused-export` still finds nothing in it: its tests and
examples use its whole API, and they count as readers.

## The rules

- A crate depends only on crates of its own layer or of a lower one. The rule `layers` of
  `cargo xtask lint` checks it by the table `LAYERS` in `xtask/src/layers.rs`, in which every crate
  of the workspace is. Layers 4 (the window) and 5 (the application) come with the new window.
- A lower crate that needs something from a higher one takes it as a value, a function or a trait.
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
| `button-tooltip` | off | It knows how Floem writes a button, phase 11 of the [plan](plan.md) rewrites it for gpui-kit. What is clicked says what it does when the pointer rests on it: `.does(…)` or `.tip(…)` in its chain of calls, or `tooltip_label(…)` around it. A view with another role, such as a row of a list or a link, needs none. |
| `other-system` | `lint:structure` | No `cfg` asks for the system (`target_os`, `target_family`, `unix`, `windows`). Aigent is for macOS; what cannot be built or tested there without a branch is in the baseline. |
| unused dependency | `lint:deps` | `cargo shear`: a dependency no code uses still makes the crate build again. |
| `layers` | `lint:structure` | See the rules above. |

- What was there before the rules is in `xtask/baseline.txt`. New findings fail, resolved lines
  are removed by the task, so the list only gets shorter. `task checks:lint:structure:fix -- --all` makes
  every unused export private.
- The exports that only the old window read are in `xtask/unread.txt`. The new window takes them off
  as it reads them. What is left after the last phase of the plan is deleted from the code. Until
  then `lint:structure:fix -- --all` would close them too, so do not run it.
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
3. Add the crate to `LAYERS` in `xtask/src/layers.rs`, in the lowest layer above every workspace
   crate it depends on.
4. If the crate uses `toml` (the workspace asks for `*`), check that `Cargo.lock` gives it the
   version the other workspace crates have, not the older one a third-party crate needs.
5. Paths to `defaults/`, `icons/` and `extra/` in `include_str!`, `include_dir!` and
   `CARGO_MANIFEST_DIR` count from the file: from `crates/<name>/src/x.rs` the repository root
   is `../../..`.
