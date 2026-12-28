//! The fake bridge as a program, for the tests of this crate. See `bridge::fake_bridge`.

fn main() {
    std::process::exit(bridge::fake_bridge::run(std::env::args().skip(1)));
}
