//! The limits of the times that an example measures. With `--limits <file>` among its arguments the
//! example compares what it has measured with its part of the file, says what is over, and ends with a
//! code that is not zero. Without it the times are only printed.
//!
//! The file is `.config/speed.toml`, which says how to write a limit. Both examples of the speed share
//! this module: `task test:speed` runs them.

use std::error::Error;
use std::process::ExitCode;
use std::time::Duration;

use toml::{Table, Value};

/// What a measurement can be limited in. The tenth that is the fastest says how long the work takes when
/// the computer does nothing else at the moment, so a busy one hardly changes it.
const PARTS: [&str; 3] = ["p10", "median", "p95"];

pub struct Limits {
    /// The name of the example in the file.
    section: &'static str,
    /// The part of the file that is of this example, `None` when nobody has asked for the limits.
    table: Option<Table>,
    measured: Vec<String>,
    wrong: Vec<String>,
}

pub fn ms(time: Duration) -> String {
    format!("{:.2} ms", time.as_secs_f64() * 1000.0)
}

impl Limits {
    /// Takes `--limits <file>` from the arguments of the program, and returns the other ones.
    pub fn from_arguments(
        section: &'static str,
    ) -> Result<(Self, Vec<String>), Box<dyn Error>> {
        let mut arguments: Vec<String> = std::env::args().skip(1).collect();
        let mut table = None;
        if let Some(at) = arguments.iter().position(|it| it == "--limits") {
            if at + 1 >= arguments.len() {
                return Err("--limits needs the file with them".into());
            }
            let file = arguments.remove(at + 1);
            arguments.remove(at);
            let mut all: Table = fs::read_to_string(&file)?.parse()?;
            table = match all.remove(section) {
                Some(Value::Table(own)) => Some(own),
                _ => return Err(format!("{file} has no table {section}").into()),
            };
        }
        let limits = Self {
            section,
            table,
            measured: Vec::new(),
            wrong: Vec::new(),
        };
        Ok((limits, arguments))
    }

    /// Prints the times that 10, 50 and 95 % of the measured ones are under and the worst one, and
    /// compares them with the limits of the measurement `name`.
    pub fn say(&mut self, name: &str, what: &str, mut times: Vec<Duration>) {
        times.sort();
        let at = |part: usize| times[(times.len() - 1) * part / 100];
        println!(
            "{what}: 10 % {}, median {}, 95 % {}, worst {}",
            ms(at(10)),
            ms(at(50)),
            ms(at(95)),
            ms(at(100))
        );
        self.measured.push(name.to_string());
        for (part, time) in PARTS.into_iter().zip([at(10), at(50), at(95)]) {
            self.compare(name, part, time);
        }
    }

    fn compare(&mut self, name: &str, part: &str, time: Duration) {
        let limits = self.table.as_ref().and_then(|it| it.get(name));
        let Some(limit) = limits.and_then(|it| it.get(part)) else {
            return;
        };
        let place = format!("{}.{name}.{part}", self.section);
        let whole = limit.as_integer().and_then(|it| i32::try_from(it).ok());
        let Some(limit) = limit.as_float().or(whole.map(f64::from)) else {
            return self.wrong.push(format!("{place} is not a number"));
        };
        if time.as_secs_f64() * 1000.0 > limit {
            println!("    over the limit of {limit} ms");
            self.wrong
                .push(format!("{place}: {} is over {limit} ms", ms(time)));
        }
    }

    /// Says what is over its limit, and which limits of the file are of nothing that was measured. The
    /// program ends with the code.
    pub fn end(mut self) -> ExitCode {
        let Some(limits) = &self.table else {
            return ExitCode::SUCCESS;
        };
        for (name, parts) in limits {
            let place = format!("{}.{name}", self.section);
            if !self.measured.contains(name) {
                self.wrong.push(format!("{place} is not measured"));
            }
            let parts = parts.as_table().map(|it| it.keys());
            for part in parts.into_iter().flatten() {
                if !PARTS.contains(&part.as_str()) {
                    self.wrong.push(format!("{place}.{part} is not known"));
                }
            }
        }
        if self.wrong.is_empty() {
            println!("{}: all is within the limits", self.section);
            return ExitCode::SUCCESS;
        }
        println!("{}: not within the limits", self.section);
        for wrong in &self.wrong {
            println!("  {wrong}");
        }
        ExitCode::FAILURE
    }
}
