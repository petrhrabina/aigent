<h1 align="center">
  <img src="extra/images/logo.png" width=200 height=200/><br>
  Aigent
</h1>

<h4 align="center">Lightning-fast And Powerful Code Editor</h4>

<details>
<summary>Aigent</summary>
> **Aigent is a fork of [Lapce](https://github.com/lapce/lapce).** The original project is at [github.com/lapce/lapce](https://github.com/lapce/lapce), with its own [documentation](https://docs.lapce.dev), releases and community. The plugins come from [plugins.lapce.dev](https://plugins.lapce.dev).

Aigent is written in Rust. Its window is being rewritten from [Floem](https://github.com/lapce/floem) to gpui-kit, see the [plan](docs/plan.md). The new window runs over made-up data for now, it does not open your files yet. The editor with the old window is in the git tag `floem-final`.
</details>

## Features of the backend
* Language servers over the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/): completion, diagnostics and code actions
* Plugins can be written in programming languages that can compile to the [WASI](https://wasi.dev/) format (C, Rust, [AssemblyScript](https://www.assemblyscript.org/))
* Files, git, search and terminals of a folder

## Installation

There are no releases yet. The [guide](docs/building-from-source.md) tells how to build Aigent from source.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

Aigent is released under the Apache License Version 2, as Lapce is. You can find a copy of the license text here: [`LICENSE`](LICENSE).
