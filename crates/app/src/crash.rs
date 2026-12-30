//! A notice of a panic. The journal has it with all its details, but the window can go away with it.

use std::{
    io,
    panic::{self, PanicHookInfo},
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};

use process::Environment;

/// How many characters of the message the notice shows.
const SHOWN: usize = 300;

/// The words come as arguments, so nothing in them can be taken for a part of the script.
const SCRIPT: [&str; 3] = [
    "on run argv",
    "display alert (item 1 of argv) message (item 2 of argv) as critical",
    "end run",
];

/// The first panic of this run shows a notice, after what the hooks before it do. It is shown by
/// another process, so it stays when this one ends.
pub(crate) fn install(log: Option<&Path>) {
    let before = panic::take_hook();
    let log = log.map(Path::to_path_buf);
    let is_shown = AtomicBool::new(false);
    panic::set_hook(Box::new(move |info| {
        before(info);
        if !is_shown.swap(true, Ordering::Relaxed)
            && let Err(error) = show(&notice(info, log.as_deref()))
        {
            eprintln!("the notice of the panic cannot be shown: {error}");
        }
    }));
}

fn show(text: &str) -> io::Result<()> {
    let mut command = Environment::inherited().command("/usr/bin/osascript");
    for line in SCRIPT {
        command.args(["-e", line]);
    }
    command
        .args(["Aigent hit an error", text])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

fn notice(info: &PanicHookInfo<'_>, log: Option<&Path>) -> String {
    let message = info
        .payload_as_str()
        .unwrap_or("panic without a text message");
    text(message, log)
}

fn text(message: &str, log: Option<&Path>) -> String {
    let mut text: String = message.chars().take(SHOWN).collect();
    if text.len() < message.len() {
        text.push('…');
    }
    if let Some(log) = log {
        text = format!("{text}\n\nDetails: {}", log.display());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_is_cut_between_characters() {
        let long = "é".repeat(SHOWN + 1);
        let expected = format!("{}…\n\nDetails: /l/run.jsonl", "é".repeat(SHOWN));
        assert_eq!(text(&long, Some(Path::new("/l/run.jsonl"))), expected);
        assert_eq!(text("short", None), "short");
    }
}
