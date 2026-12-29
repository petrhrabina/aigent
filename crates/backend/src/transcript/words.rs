//! What a text in the voice of the user means. Claude Code writes under it too: what a command of its
//! own has printed, that the user has stopped it, reminders for Claude.

use serde_json::Value;

const REMINDER: &str = "system-reminder";

#[derive(Debug, PartialEq)]
pub(super) enum Words {
    /// The user has written it.
    Prompt(String),
    /// Claude Code has answered by itself, for example to `/context`.
    Output(String),
    Stopped,
    /// It is only for Claude.
    Nothing,
}

pub(super) fn meaning(text: &str) -> Words {
    let text = without_reminders(text);
    let start = text.trim_start();
    let begins = |tag: &str| {
        start
            .strip_prefix('<')
            .is_some_and(|rest| rest.starts_with(tag))
    };

    if start.is_empty() {
        Words::Nothing
    } else if is_interruption(start) {
        Words::Stopped
    } else if begins("command-name>") || begins("command-message>") {
        let name = inside(start, "command-name").unwrap_or_default();
        let arguments = inside(start, "command-args").unwrap_or_default();
        Words::Prompt(format!("{name} {arguments}").trim().to_string())
    } else if begins("bash-input>") {
        Words::Prompt(format!("!{}", inside(start, "bash-input").unwrap_or(start)))
    } else if ["local-command-std", "bash-std"]
        .iter()
        .any(|tag| begins(tag))
    {
        match output_of_command(start) {
            "" => Words::Nothing,
            output => Words::Output(output.to_string()),
        }
    } else if begins("local-command-caveat>") || begins("task-notification>") {
        Words::Nothing
    } else {
        Words::Prompt(text)
    }
}

/// Claude Code says so in place of a message and in place of a result of a tool.
pub(super) fn is_interruption(text: &str) -> bool {
    text.trim_start()
        .starts_with("[Request interrupted by user")
}

/// What a command of Claude Code has printed, without the tag around it.
pub(super) fn output_of_command(text: &str) -> &str {
    let tags = [
        "local-command-stdout",
        "local-command-stderr",
        "bash-stdout",
        "bash-stderr",
    ];
    tags.iter()
        .filter_map(|tag| inside(text, tag))
        .find(|output| !output.is_empty())
        .unwrap_or(if text.trim_start().starts_with('<') {
            ""
        } else {
            text.trim()
        })
}

/// What Claude Code adds for Claude to messages and to outputs of tools.
pub(super) fn without_reminders(text: &str) -> String {
    let (open, close) = (format!("<{REMINDER}>"), format!("</{REMINDER}>"));
    let mut left = text.to_string();
    while let Some(start) = left.find(&open) {
        let Some(length) = left[start..].find(&close) else {
            break;
        };
        left.replace_range(start..start + length + close.len(), "");
    }
    if left.len() == text.len() {
        return left;
    }
    left.trim_end().to_string()
}

/// An error of the API with what the user can do about it, when that is known. `kind` is the one that
/// Claude Code gives it, a stored conversation has only the text.
pub(super) fn with_advice(text: String, kind: Option<&str>) -> String {
    let is_login = matches!(
        kind,
        Some("authentication_failed" | "oauth_org_not_allowed")
    ) || text.contains("/login");
    let is_network = ["Unable to connect", "Connection error"]
        .iter()
        .any(|it| text.contains(it));
    let advice = match (is_login, is_network) {
        (true, _) => {
            "Run `claude` in a terminal, log in with `/login`, and send the message again."
        }
        (_, true) => "Check the network and send the message again.",
        _ => return text,
    };
    match text.trim() {
        "" => advice.to_string(),
        text => format!("{text}\n{advice}"),
    }
}

/// A picture or a document that the window does not show yet.
pub(super) fn placeholder(block: &Value) -> String {
    format!("[{}]", block["type"].as_str().unwrap_or("unknown"))
}

fn inside<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    let (inside, _) = rest.split_once(&format!("</{tag}>"))?;
    Some(inside.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_also_writes_in_the_voice_of_the_user() {
        let prompt = |text: &str| Words::Prompt(text.to_string());
        let output = |text: &str| Words::Output(text.to_string());
        for (text, expected) in [
            ("  Fix it\n", prompt("  Fix it\n")),
            ("<b>Fix</b> it", prompt("<b>Fix</b> it")),
            ("[Request interrupted by user for tool use]", Words::Stopped),
            (
                "<command-message>model</command-message>\n<command-name>/model</command-name>\n\
                 <command-args>opus</command-args>",
                prompt("/model opus"),
            ),
            (
                "<command-name>/compact</command-name><command-args></command-args>",
                prompt("/compact"),
            ),
            ("<bash-input>ls -l</bash-input>", prompt("!ls -l")),
            (
                "<bash-stdout></bash-stdout><bash-stderr>no such file</bash-stderr>",
                output("no such file"),
            ),
            (
                "<local-command-stdout>Set the model</local-command-stdout>",
                output("Set the model"),
            ),
            (
                "<local-command-stdout></local-command-stdout>",
                Words::Nothing,
            ),
            (
                "<local-command-caveat>x</local-command-caveat>",
                Words::Nothing,
            ),
            ("<system-reminder>x</system-reminder>", Words::Nothing),
            (
                "Fix it\n<system-reminder>x</system-reminder>",
                prompt("Fix it"),
            ),
            (" \n", Words::Nothing),
        ] {
            assert_eq!(meaning(text), expected, "{text}");
        }
    }

    #[test]
    fn an_error_says_what_to_do_when_it_is_known() {
        let advised = |text: &str, kind| with_advice(text.to_string(), kind);
        for (text, kind) in [
            ("Invalid API key", Some("authentication_failed")),
            ("Not logged in · Please run /login", None),
        ] {
            let advised = advised(text, kind);
            assert!(advised.starts_with(text), "{advised}");
            assert!(advised.contains("`claude` in a terminal"), "{advised}");
        }
        let network = "API Error: Unable to connect to API (ConnectionRefused)";
        assert!(advised(network, Some("unknown")).contains("Check the network"));
        assert_eq!(advised("Overloaded", Some("overloaded")), "Overloaded");
        // Nothing was said, such as a placeholder of Claude Code.
        assert_eq!(advised("", None), "");
    }

    #[test]
    fn a_reminder_without_an_end_stays() {
        let text = "a <system-reminder> b";
        assert_eq!(without_reminders(text), text);
    }
}
