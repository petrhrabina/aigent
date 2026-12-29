# Building from source

Aigent is an application for macOS. It builds for Linux too, but only so that its tests can run in
CI; no package is made there.

1. Install Rust with [rustup](https://rustup.rs/), the Command Line Tools of Xcode
   (`xcode-select --install`) and [Task](https://taskfile.dev/).

2. Clone the repository and set up its Git hooks:

   ```sh
   git clone https://github.com/petrhrabina/aigent.git ~/aigent
   cd ~/aigent
   task repo:setup
   ```

3. Build and test it:

   ```sh
   task checks:check
   task test
   ```

There is no application to start until the new window comes, see the [plan](plan.md). The one with the
old window is built from the git tag `floem-final`.
