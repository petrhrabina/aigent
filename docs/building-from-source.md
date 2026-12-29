# Building from source

Aigent is an application for macOS with Apple silicon and builds nowhere else.

1. Install Rust with [rustup](https://rustup.rs/), the Command Line Tools of Xcode
   (`xcode-select --install`), [Task](https://taskfile.dev/) and [Bun](https://bun.sh/), which
   compiles the program inside the crate `claude-agent`. The tests of that crate need
   [Claude Code](https://code.claude.com/docs) installed, not logged in.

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

4. Start it with `task run`. The window is over made-up data until it gets the real backend, see the
   [plan](plan.md). The application with the old window is built from the git tag `floem-final`.
