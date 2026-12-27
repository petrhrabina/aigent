//! The scriptable fake ACP agent as a program; see `acp::fake_agent`.
//!
//! Usage: `fake_acp_agent [--script "<directives>"] [--on-start "<directives>"]`

use std::io;

use acp::fake_agent::{Config, run};

fn main() {
    let config = Config::from_env_and_args(std::env::args().skip(1));
    let code = run(io::stdin(), io::stdout(), io::stderr(), config);
    std::process::exit(code);
}
