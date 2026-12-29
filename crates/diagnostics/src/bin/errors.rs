//! Prints the journal of problems: without an argument the last run in short, with a number `N` the
//! whole N-th from the end.

use std::process::ExitCode;
use std::{env, fs};

use serde_json::Value;

fn main() -> ExitCode {
    let path = match paths::Directory::logs_directory() {
        Ok(folder) => folder.join("problems.jsonl"),
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("cannot read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let mut problems: Vec<Value> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        match serde_json::from_str(line) {
            Ok(problem) => problems.push(problem),
            // A crash in the middle of a write can break a line.
            Err(error) => eprintln!("line {} is damaged: {error}", number + 1),
        }
    }

    match env::args().nth(1) {
        None => print_last_run(&problems),
        Some(argument) => {
            let problem = argument
                .parse()
                .ok()
                .and_then(|number: usize| problems.len().checked_sub(number))
                .and_then(|index| problems.get(index));
            let Some(problem) = problem else {
                eprintln!(
                    "there is no problem {argument} from the end, there are {}",
                    problems.len()
                );
                return ExitCode::FAILURE;
            };
            println!("{problem:#}");
        }
    }
    ExitCode::SUCCESS
}

fn print_last_run(problems: &[Value]) {
    let Some(last) = problems.last() else {
        return println!("No problems.");
    };
    println!("{}", text(&last["run"]));
    for (index, problem) in problems.iter().enumerate() {
        if problem["run"] != last["run"] {
            continue;
        }
        let causes: Vec<_> = problem["error"]
            .as_array()
            .into_iter()
            .flatten()
            .map(text)
            .collect();
        println!(
            "{:>4}  {}  {:5}  {}  {}",
            problems.len() - index,
            text(&problem["time"]),
            text(&problem["level"]),
            text(&problem["message"]),
            causes.join(": "),
        );
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("–")
}
