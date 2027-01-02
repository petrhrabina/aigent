# Building from source

Aigent is an application for macOS with Apple silicon and builds nowhere else.

1. Install Rust with [rustup](https://rustup.rs/), the Command Line Tools of Xcode
   (`xcode-select --install`), which also have the `libclang` that `libproc` needs to build, [Task](https://taskfile.dev/) and [Bun](https://bun.sh/), which
   compiles the program inside the crate `claude_agent`. The tests of that crate need
   [Claude Code](https://code.claude.com/docs) installed, not logged in.

2. Clone the repository and set up its Git hooks:

   ```sh
   git clone https://github.com/petrhrabina/aigent.git ~/aigent
   cd ~/aigent
   task setup
   ```

3. Build and test it:

   ```sh
   task merge
   ```

4. Start it with `task dev`, or put it into `/Applications` with `task release`.

## Profiles

| Profile | For | What it is |
| --- | --- | --- |
| `fastdev` | `task dev` | our crates are quick to build, the libraries and the two crates of the terminal are quick to run |
| `checks` | the checks and the tests | nothing is optimised and there is no debug information |
| `release-lto` | `task release` | the release |

`fastdev` has only the numbers of lines, so that the journal of problems says where the application has crashed.

## The size of `target/`

Cargo never deletes what it has built, and each change of our crates leaves another copy of them. The commit hook runs
`.githooks/scripts/sweep-build.sh`, which cleans `target/` once it is over 25 GB or the disk has less than 40 GB free. Our crates go and the
built libraries stay, as those take the longest and rarely change. `cargo-sweep` is not used: it does not know the layout of
the folder and finds nothing.
