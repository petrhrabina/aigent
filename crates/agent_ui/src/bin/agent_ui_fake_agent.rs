//! The scriptable fake ACP agent of the `acp` crate as a program of this
//! crate, so that `cargo test -p agent_ui` builds it and the tests find it
//! through `CARGO_BIN_EXE_agent_ui_fake_agent`. See `acp::fake_agent`.

use std::io;

use acp::fake_agent::{Config, run};

fn main() {
    let config = Config::from_env_and_args(std::env::args().skip(1));
    let code = run(io::stdin(), io::stdout(), io::stderr(), config);
    std::process::exit(code);
}
