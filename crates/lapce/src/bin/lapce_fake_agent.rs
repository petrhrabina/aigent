//! The scriptable fake agent of the `acp` crate as a program of this package: the UI tests
//! set `agent.command` to it, through `CARGO_BIN_EXE_lapce_fake_agent`. It talks to no
//! service. See `acp::fake_agent`.

use std::io;

use acp::fake_agent::{Config, run};

fn main() {
    let config = Config::from_env_and_args(std::env::args().skip(1));
    let code = run(io::stdin(), io::stdout(), io::stderr(), config);
    std::process::exit(code);
}
