//! What the app gives the message of the Agent panel: what is pasted and dropped, the colours of
//! the files it names, and the lines in the links of the messages.

use std::path::{Path, PathBuf};

use agent_ui::{
    AgentPanelData, PreparedImage, PromptImage, prepare_image, prepare_pixels,
};
use app_types::focus::Focus;
use floem::{
    Clipboard,
    reactive::{Effect, RwSignal, SignalGet, SignalUpdate, SignalWith},
};
use markdown::LinkTarget;
use rpc::style::{LineStyle, Style};

use crate::agent::{AgentData, text_of};

/// Whether the file at `path` is an image a message can have.
fn is_image(path: &Path) -> bool {
    let extension = path.extension().and_then(|of| of.to_str());
    extension.is_some_and(|extension| {
        let extension = extension.to_ascii_lowercase();
        ["png", "jpg", "jpeg", "gif", "webp"].contains(&extension.as_str())
    })
}

impl AgentData {
    /// Adds an image that `make` reads on a thread of its own, which can take a while.
    fn attach(
        &self,
        make: impl FnOnce() -> Result<PreparedImage, String> + Send + 'static,
    ) {
        let panel: AgentPanelData = self.panel.clone();
        let send = self.common.scope.create_sender(move |image| match image {
            Ok(image) => panel.attach_image(PromptImage::new(image)),
            Err(problem) => panel.report_problem(problem),
        });
        std::thread::spawn(move || send(make()));
    }

    /// Adds files to the message: images as they are, and the others by their names.
    pub(crate) fn add_files(&self, paths: &[PathBuf]) {
        for path in paths {
            if is_image(path) {
                let path = path.clone();
                self.attach(move || {
                    let bytes = std::fs::read(&path).map_err(|err| {
                        format!("{} cannot be read: {err}", path.display())
                    })?;
                    prepare_image(bytes)
                });
            } else {
                self.panel.mention(path, path.is_dir(), None);
            }
        }
        if self.common.focus.get_untracked() != Focus::Agent {
            self.common.focus.set(Focus::Agent);
        }
    }

    /// Adds the image in the clipboard to the message, or the image file whose path is there.
    /// Returns `false` when there is a text, which the editor pastes.
    pub(crate) fn paste_image(&self) -> bool {
        match Clipboard::get_contents() {
            // A file copied in Finder is its path here.
            Ok(text) => {
                let path = Path::new(text.trim());
                let is_file = path.is_absolute() && is_image(path) && path.is_file();
                if is_file {
                    self.add_files(&[path.to_path_buf()]);
                }
                is_file
            }
            Err(_) => {
                let image = arboard::Clipboard::new()
                    .and_then(|mut clipboard| clipboard.get_image());
                match image {
                    Ok(image) => {
                        let (width, height) = (image.width, image.height);
                        let pixels = image.bytes.into_owned();
                        self.attach(move || prepare_pixels(width, height, pixels));
                        true
                    }
                    Err(err) => {
                        tracing::debug!("no image in the clipboard: {err}");
                        false
                    }
                }
            }
        }
    }

    /// Colours the files that are named in the message.
    pub(crate) fn mark_mentions(&self) {
        let editor = self.editor.clone();
        let cwd = self.folder.clone();
        let marked: RwSignal<Vec<std::ops::Range<usize>>> =
            RwSignal::new(Vec::new());
        Effect::new(move |_| {
            let text = text_of(&editor);
            let ranges = agent_ui::mentioned(&text, &cwd, Path::exists);
            // The styles move with the text, so they are set also when the ranges stay.
            if ranges.is_empty() && marked.with_untracked(Vec::is_empty) {
                return;
            }
            let styles = ranges.iter().map(|range| LineStyle {
                start: range.start,
                end: range.end,
                style: Style {
                    fg_color: Some("markup.link.text".to_string()),
                },
            });
            editor.doc().set_styles(styles.collect());
            marked.set(ranges);
        });
    }
}

/// Agents write the line of a file also as `src/main.rs:10`. Such a link as one with `#L10`.
pub(crate) fn file_with_line(target: &LinkTarget, destination: &str) -> LinkTarget {
    let (path, fragment) = match target {
        LinkTarget::File { path, fragment } => (path.as_str(), fragment.as_ref()),
        // `main.rs:10` looks as an address with a scheme.
        LinkTarget::Other { .. } => (destination, None),
        other => return other.clone(),
    };
    let is_number =
        |text: &str| !text.is_empty() && text.bytes().all(|of| of.is_ascii_digit());
    let mut parts = path.splitn(3, ':');
    let file = parts.next().unwrap_or_default();
    let line = parts.next().filter(|line| is_number(line));
    let has_other_end = parts.next().is_some_and(|column| !is_number(column));
    match line.filter(|_| fragment.is_none() && !has_other_end) {
        Some(line) => LinkTarget::File {
            path: file.to_string(),
            fragment: Some(format!("L{line}")),
        },
        None => target.clone(),
    }
}

#[cfg(test)]
mod tests {
    use markdown::{LinkTarget, classify_link};

    use super::{file_with_line, is_image};

    fn file(path: &str, fragment: Option<&str>) -> LinkTarget {
        LinkTarget::File {
            path: path.to_string(),
            fragment: fragment.map(str::to_string),
        }
    }

    #[test]
    fn a_line_after_a_colon_is_a_place_in_the_file() {
        let links = [
            ("src/main.rs:10", file("src/main.rs", Some("L10"))),
            ("main.rs:10", file("main.rs", Some("L10"))),
            ("/a/main.rs:10:5", file("/a/main.rs", Some("L10"))),
            ("src/main.rs#L3", file("src/main.rs", Some("L3"))),
            ("src/a:b", file("src/a:b", None)),
        ];
        for (link, expected) in links {
            let target = classify_link(link);
            assert_eq!(file_with_line(&target, link), expected, "{link}");
        }
        for link in ["tel:+420", "https://example.com:80/", "#top"] {
            let target = classify_link(link);
            assert_eq!(file_with_line(&target, link), target, "{link}");
        }
    }

    #[test]
    fn images_are_known_by_their_names() {
        assert!(is_image("a/B.PNG".as_ref()));
        assert!(!is_image("a/png".as_ref()));
        assert!(!is_image("a/b.svg".as_ref()));
    }
}
