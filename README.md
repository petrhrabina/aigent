<h1 align="center">
  <img src="extra/images/logo.png" width=200 height=200/><br>
  Aigent
</h1>

<h4 align="center">Lightning-fast And Powerful Code Editor</h4>

<details>
<summary>Aigent</summary>
> **Aigent is a fork of [Lapce](https://github.com/lapce/lapce).** The original project is at [github.com/lapce/lapce](https://github.com/lapce/lapce), with its own [documentation](https://docs.lapce.dev), releases and community.

Aigent is written in Rust for macOS with Apple silicon. Its window is in gpui-kit. The editor with the old window, which was in [Floem](https://github.com/lapce/floem), is in the git tag `floem-final`.
</details>

## Features
* Conversations with [Claude Code](https://code.claude.com/docs), each over a workspace, a project or a git worktree
* Workflows of agents, and pages made of the data that they find out
* An editor with language servers over the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/): completion, diagnostics and code actions
* Plugins of Lapce, which start the language servers. They run in [WASI](https://wasi.dev/) and are installed from a [folder of yours](docs/settings.md#pluginy)
* Terminals over the library of [Ghostty](https://ghostty.org/), the changes in git, and the search in files

## Installation

There are no releases yet. The [guide](docs/building-from-source.md) tells how to build Aigent from source.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Aigent is released under the Apache License Version 2, as Lapce is. You can find a copy of the license text here: [`LICENSE`](LICENSE).
