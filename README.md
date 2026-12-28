<h1 align="center">
  <img src="extra/images/logo.png" width=200 height=200/><br>
  Aigent
</h1>

<h4 align="center">Lightning-fast And Powerful Code Editor</h4>

<div align="center">
  <a href="https://github.com/petrhrabina/aigent/actions/workflows/ci.yml" target="_blank">
    <img src="https://github.com/petrhrabina/aigent/actions/workflows/ci.yml/badge.svg" />
  </a>
</div>
<br/>

<details>
<summary>Aigent</summary>
> **Aigent is a fork of [Lapce](https://github.com/lapce/lapce).** The original project is at [github.com/lapce/lapce](https://github.com/lapce/lapce), with its own [documentation](https://docs.lapce.dev), releases and community. The plugins come from [plugins.lapce.dev](https://plugins.lapce.dev).

Aigent is written in pure Rust, with a UI in [Floem](https://github.com/lapce/floem). It is designed with [Rope Science](https://xi-editor.io/docs/rope_science_00.html) from the [Xi-Editor](https://github.com/xi-editor/xi-editor), enabling lightning-fast computation, and leverages [wgpu](https://github.com/gfx-rs/wgpu) for rendering. More information about the features of Lapce can be found on the [main website](https://lapce.dev) and user documentation can be found on [GitBook](https://docs.lapce.dev/).
</details>

![](extra/images/screenshot.png)

## Features
* Built-in LSP ([Language Server Protocol](https://microsoft.github.io/language-server-protocol/)) support to give you intelligent code features such as: completion, diagnostics and code actions
* Plugins can be written in programming languages that can compile to the [WASI](https://wasi.dev/) format (C, Rust, [AssemblyScript](https://www.assemblyscript.org/))
* Built-in terminal, so you can execute commands in your workspace, without leaving Aigent.
* Tasks: the play button and the command `Run Task` list the tasks of your `Taskfile.yml` and run the chosen one in a terminal ([Task](https://taskfile.dev) has to be installed)
* Agent panel: a chat with a coding agent that works in the open workspace, through the bridge of [Builders](https://github.com/petrhrabina/builders) ([docs/agent-panel.md](docs/agent-panel.md))
* Projects panel: the projects you work on and the threads of their agents, over the file explorer ([docs/projects.md](docs/projects.md))
* Workflows panel: start, watch and stop the workflows of Builders ([docs/workflows-panel.md](docs/workflows-panel.md))
* Pages: the MDX documents of a project shown live, with tables, trees and charts ([docs/pages.md](docs/pages.md))
* Markdown preview with Mermaid diagrams and formulas ([docs/markdown-preview.md](docs/markdown-preview.md))

## Installation

There are no releases yet. The [guide](docs/building-from-source.md) tells how to build Aigent from source.
On macOS `task mac:install` builds `Aigent.app` and puts it in `/Applications`. A running Aigent stays the old version until you quit it with Cmd+Q.

The agent, the workflows and the pages need the bridge of Builders. The section `[bridge]` of the settings names it: [docs/bridge-protocol.md](docs/bridge-protocol.md).

On its first start Aigent copies the settings, plugins, themes and sessions of an installed Lapce to a folder of its own. Lapce's stay as they are.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Aigent is released under the Apache License Version 2, as Lapce is. You can find a copy of the license text here: [`LICENSE`](LICENSE).
