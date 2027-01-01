//! How the choices of Claude are called for the user.

use thread::{Chat, Model};

/// What the model of the thread is called on a button.
pub(crate) fn model_name(chat: &Chat) -> String {
    let chosen = chat.options.model.as_deref().unwrap_or(Model::DEFAULT);
    let known = chat.models.iter().find(|it| it.value == chosen);
    match chosen {
        Model::DEFAULT => "Default".to_string(),
        _ => known.map_or(chosen, |it| short(&it.name)).to_string(),
    }
}

/// The name without a remark in brackets, such as that it is recommended.
fn short(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

pub(crate) fn effort_name(effort: &str) -> String {
    match effort {
        "xhigh" => "Extra high".to_string(),
        effort => {
            let mut letters = effort.chars();
            let first = letters.next().map(|it| it.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{effort_name, short};

    #[test]
    fn names_from_claude_are_made_short_for_a_button() {
        assert_eq!(short("Default (recommended)"), "Default");
        assert_eq!(short("Opus"), "Opus");
        assert_eq!(effort_name("low"), "Low");
        assert_eq!(effort_name("xhigh"), "Extra high");
        assert_eq!(effort_name(""), "");
    }
}
