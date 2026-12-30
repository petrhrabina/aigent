//! `cargo xtask`: how the code is divided into crates and modules.
//!
//! - `lint [--fix [--all] | --bless]` fails on what a rule can decide: see [`lint`].
//! - `crates --timings <file>` ranks the splits that would save build time: see [`cost`].
//! - `exports [crate]` shows which exports are used together: see [`exports`].

mod buttons;
mod cost;
mod direction;
mod exports;
mod graph;
mod lint;
mod modules;
mod rebuilds;
mod source;
mod systems;
mod workspace;

use std::process::ExitCode;

use anyhow::{Result, bail};

use crate::{lint::Mode, workspace::Workspace};

const USAGE: &str = "usage: cargo xtask lint [--fix [--all] | --bless]
       cargo xtask exports [CRATE]
       cargo xtask crates --timings FILE [--crate NAME] [--since DATE]";

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("xtask: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// Whether what was asked for has passed.
fn run() -> Result<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, args) = match args.split_first() {
        Some((command, args)) => (command.as_str(), args),
        None => bail!(USAGE),
    };
    match command {
        "lint" => {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let mode = match args[..] {
                [] => Mode::Check,
                ["--fix"] => Mode::Fix,
                ["--fix", "--all"] => Mode::FixAll,
                ["--bless"] => Mode::Bless,
                _ => bail!(USAGE),
            };
            lint::run(&Workspace::read()?, mode)
        }
        "exports" => {
            exports::report(&Workspace::read()?, args.first().map(String::as_str))
        }
        "crates" => cost::report(&Workspace::read()?, &cost::Options::parse(args)?),
        _ => bail!(USAGE),
    }
}
