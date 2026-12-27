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

> **Aigent is a fork of [Lapce](https://github.com/lapce/lapce).** The original project is at [github.com/lapce/lapce](https://github.com/lapce/lapce), with its own [documentation](https://docs.lapce.dev), releases and community. The plugins come from [plugins.lapce.dev](https://plugins.lapce.dev).

Aigent is written in pure Rust, with a UI in [Floem](https://github.com/lapce/floem). It is designed with [Rope Science](https://xi-editor.io/docs/rope_science_00.html) from the [Xi-Editor](https://github.com/xi-editor/xi-editor), enabling lightning-fast computation, and leverages [wgpu](https://github.com/gfx-rs/wgpu) for rendering. More information about the features of Lapce can be found on the [main website](https://lapce.dev) and user documentation can be found on [GitBook](https://docs.lapce.dev/).

![](extra/images/screenshot.png)

## Features

* Built-in LSP ([Language Server Protocol](https://microsoft.github.io/language-server-protocol/)) support to give you intelligent code features such as: completion, diagnostics and code actions
* Modal editing support as first class citizen (Vim-like, and toggleable)
* Built-in remote development support inspired by [VSCode Remote Development](https://code.visualstudio.com/docs/remote/remote-overview). Enjoy the benefits of a "local" experience, and seamlessly gain the full power of a remote system.
* Plugins can be written in programming languages that can compile to the [WASI](https://wasi.dev/) format (C, Rust, [AssemblyScript](https://www.assemblyscript.org/))
* Built-in terminal, so you can execute commands in your workspace, without leaving Aigent.
* Agent panel: a chat with a coding agent that works in the open workspace, over the [Agent Client Protocol](https://agentclientprotocol.com) ([docs/agent-panel.md](docs/agent-panel.md))
* Markdown preview with Mermaid diagrams ([docs/markdown-preview.md](docs/markdown-preview.md))

## Installation

There are no releases yet. The [guide](docs/building-from-source.md) tells how to build Aigent from source.

On its first start Aigent copies the settings, plugins, themes and sessions of an installed Lapce to a folder of its own. Lapce's stay as they are.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Aigent is released under the Apache License Version 2, as Lapce is. You can find a copy of the license text here: [`LICENSE`](LICENSE).
