//! The fake bridge of the `bridge` crate as a program of this package: the UI tests set
//! `bridge.command` to it, through `CARGO_BIN_EXE_lapce_fake_bridge`. It talks to no service.
//! See `bridge::fake_bridge`.

fn main() {
    std::process::exit(bridge::fake_bridge::run(std::env::args().skip(1)));
}
