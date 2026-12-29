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

3. Build and start it, with a folder to open:

   ```sh
   task run -- ~/code/project
   ```

`task mac:install` puts `Aigent.app` into `/Applications`.
