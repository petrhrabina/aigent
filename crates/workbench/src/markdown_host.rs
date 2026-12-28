//! What the Markdown views (`markdown_view`) get from the application: the theme made from the
//! configuration, the syntax highlighter, and the callbacks for links, images and copied text.
//!
//! The preview tab ([`crate::markdown_preview`]), the hover popup and the plugin page use it.

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use app_types::{
    editor_location::{EditorLocation, EditorPosition},
    markdown_preview::is_markdown_path,
};
use command::InternalCommand;
use common::CommonData;
use floem::{
    peniko::Color,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    views::editor::text::SystemClipboard,
};
use floem_rope::Rope;
use language::{language::LapceLanguage, register::Clipboard, syntax::Syntax};
use markdown::LinkTarget;
use markdown_view::{AlertColors, ImageSource, MarkdownCallbacks, MarkdownTheme};
use settings::{LapceConfig, color::LapceColor};

/// The largest remote image that is shown, in bytes.
const MAX_REMOTE_IMAGE_BYTES: usize = 32 * 1024 * 1024;

/// The colours and fonts of the application a Markdown theme is made from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThemeInputs {
    /// The editor's background, which the Markdown is shown on.
    pub background: Color,
    /// The editor's text colour.
    pub foreground: Color,
    /// The editor's colour of de-emphasised text.
    pub dim: Color,
    /// The colour of links.
    pub link: Color,
    /// The colour of borders.
    pub border: Color,
    /// The colour of block quotes.
    pub blockquote: Color,
    /// The colour of errors.
    pub error: Color,
    /// The colour of warnings.
    pub warning: Color,
    /// The colour of additions, for tips.
    pub added: Color,
    /// An accent colour for what is marked important.
    pub accent: Color,
    /// The background of selected text.
    pub selection: Color,
    /// The font families of prose, as the settings have them.
    pub prose_font_family: String,
    /// The font size of prose.
    pub prose_font_size: f32,
    /// The font families of code, as the settings have them.
    pub code_font_family: String,
    /// The font size of code.
    pub code_font_size: f32,
}

impl ThemeInputs {
    /// The inputs of the document theme: prose in the UI font, code in the editor's.
    pub(crate) fn from_config(config: &LapceConfig) -> Self {
        Self {
            background: config.color(LapceColor::EDITOR_BACKGROUND),
            foreground: config.color(LapceColor::EDITOR_FOREGROUND),
            dim: config.color(LapceColor::EDITOR_DIM),
            link: config.color(LapceColor::EDITOR_LINK),
            border: config.color(LapceColor::LAPCE_BORDER),
            blockquote: config.color(LapceColor::MARKDOWN_BLOCKQUOTE),
            error: config.color(LapceColor::LAPCE_ERROR),
            warning: config.color(LapceColor::LAPCE_WARN),
            added: config.color(LapceColor::SOURCE_CONTROL_ADDED),
            accent: config.color(LapceColor::TERMINAL_MAGENTA),
            selection: config.color(LapceColor::EDITOR_SELECTION),
            prose_font_family: config.ui.font_family.clone(),
            prose_font_size: config.ui.font_size() as f32,
            code_font_family: config.editor.font_family.clone(),
            code_font_size: config.editor.font_size() as f32,
        }
    }
}

/// The theme of rendered Markdown for the application's colours and fonts.
pub(crate) fn theme_from(inputs: &ThemeInputs) -> MarkdownTheme {
    let dark = is_dark(inputs.background);
    let base = if dark {
        MarkdownTheme::dark()
    } else {
        MarkdownTheme::light()
    };
    // A surface slightly off the background, towards the text colour.
    let raised = mix(inputs.background, inputs.foreground, 0.06);
    let font_size =
        if inputs.prose_font_size.is_finite() && inputs.prose_font_size > 0.0 {
            inputs.prose_font_size
        } else {
            base.font_size
        };
    let code_font_scale =
        if inputs.code_font_size.is_finite() && inputs.code_font_size > 0.0 {
            inputs.code_font_size / font_size
        } else {
            base.code_font_scale
        };
    let monospace_font_family = if inputs.code_font_family.trim().is_empty() {
        base.monospace_font_family.clone()
    } else {
        inputs.code_font_family.clone()
    };
    MarkdownTheme {
        dark,
        background: inputs.background,
        text: inputs.foreground,
        dim_text: inputs.dim,
        heading: inputs.foreground,
        link: inputs.link,
        code_text: inputs.foreground,
        code_block_background: raised,
        inline_code_background: inputs.foreground.with_alpha(0.1),
        blockquote_bar: inputs.border,
        blockquote_text: inputs.blockquote,
        table_border: inputs.border,
        table_header_background: raised,
        rule: inputs.border,
        alerts: AlertColors {
            note: inputs.link,
            tip: inputs.added,
            important: inputs.accent,
            warning: inputs.warning,
            caution: inputs.error,
        },
        selection: inputs.selection,
        error: inputs.error,
        prose_font_family: inputs.prose_font_family.clone(),
        monospace_font_family,
        font_size,
        code_font_scale,
        ..base
    }
}

/// The theme of a Markdown document shown in an editor tab.
pub(crate) fn markdown_theme(config: &LapceConfig) -> MarkdownTheme {
    theme_from(&ThemeInputs::from_config(config))
}

/// The theme of Markdown in the hover box: on the panels' background, with less space between
/// its blocks than a document has.
pub fn hover_theme(config: &LapceConfig) -> MarkdownTheme {
    let inputs = ThemeInputs {
        background: config.color(LapceColor::PANEL_BACKGROUND),
        ..ThemeInputs::from_config(config)
    };
    MarkdownTheme {
        block_spacing: HOVER_BLOCK_SPACING,
        ..theme_from(&inputs)
    }
}

/// The space between the blocks of a hover box, in pixels.
const HOVER_BLOCK_SPACING: f32 = 8.0;

/// Whether `color` is a dark surface, by its perceived brightness.
pub(crate) fn is_dark(color: Color) -> bool {
    let rgba = color.to_rgba8();
    let brightness = 0.299 * f64::from(rgba.r)
        + 0.587 * f64::from(rgba.g)
        + 0.114 * f64::from(rgba.b);
    brightness < 128.0
}

/// `from` moved towards `to` by `amount` (0 to 1), opaque.
fn mix(from: Color, to: Color, amount: f64) -> Color {
    let (from, to) = (from.to_rgba8(), to.to_rgba8());
    let channel = |from: u8, to: u8| {
        let value = f64::from(from) + (f64::from(to) - f64::from(from)) * amount;
        value.round().clamp(0.0, 255.0) as u8
    };
    Color::from_rgb8(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
    )
}

/// The colours of `code` in the language a fenced block names, from the tree-sitter grammar and
/// the theme. `None` when the language is not known or its grammar is not installed.
pub fn highlight_code(
    config: &LapceConfig,
    language: &str,
    code: &str,
) -> Option<Vec<(Range<usize>, Color)>> {
    highlight(config, LapceLanguage::from_tag(language)?, code)
}

/// The colours of `code` in `language`.
pub(crate) fn highlight(
    config: &LapceConfig,
    language: LapceLanguage,
    code: &str,
) -> Option<Vec<(Range<usize>, Color)>> {
    let mut syntax = Syntax::from_language(language);
    if let Err(err) = syntax.parse(0, Rope::from(code), None) {
        // The code block stays readable without colours.
        tracing::warn!("highlighting a {language:?} code block failed: {err:?}");
        return None;
    }
    let styles = syntax.styles?;
    Some(
        styles
            .iter()
            .filter_map(|(range, style)| {
                let color = style
                    .fg_color
                    .as_ref()
                    .and_then(|name| config.style_color(name))?;
                Some((range.start..range.end, color))
            })
            .collect(),
    )
}

/// What a click on a link does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAction {
    /// Hands the URL to the operating system.
    OpenUri(String),
    /// Opens a file in the editor.
    OpenFile {
        /// The file's path, absolute.
        path: PathBuf,
        /// Where in the file to go.
        place: FilePlace,
    },
    /// Nothing the application does: an anchor of the same document, which the view follows
    /// itself, an empty link, or a link that is not opened.
    Nothing,
}

/// The place in a file a link's fragment names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilePlace {
    /// No place: the file is opened where it was left.
    None,
    /// A line, 0-based (`#L10` is line 9).
    Line(usize),
    /// A heading, by its anchor (`guide.md#install`).
    Anchor(String),
}

/// What a click on a link with destination `target` does, in a document whose folder is
/// `base_dir`. A relative path in a document without a folder opens nothing.
pub(crate) fn resolve_link(
    target: &LinkTarget,
    base_dir: Option<&Path>,
) -> LinkAction {
    match target {
        LinkTarget::External { url } => {
            // A protocol-relative URL has no scheme for the system to open it with.
            match url.strip_prefix("//") {
                Some(rest) => LinkAction::OpenUri(format!("https://{rest}")),
                None => LinkAction::OpenUri(url.clone()),
            }
        }
        LinkTarget::File { path, fragment } => {
            let Some(path) = resolve_path(path, base_dir) else {
                return LinkAction::Nothing;
            };
            let place = match fragment.as_deref() {
                None | Some("") => FilePlace::None,
                Some(fragment) => match line_of_fragment(fragment) {
                    Some(line) => FilePlace::Line(line),
                    None => FilePlace::Anchor(fragment.to_string()),
                },
            };
            LinkAction::OpenFile { path, place }
        }
        LinkTarget::Anchor { .. } | LinkTarget::Other { .. } | LinkTarget::Empty => {
            LinkAction::Nothing
        }
    }
}

/// `path` as written in a document whose folder is `base_dir`, absolute and without `.` and
/// `..`. `None` for an empty path and for a relative one without a folder.
pub(crate) fn resolve_path(path: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    if path.is_empty() {
        return None;
    }
    let path = Path::new(path);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir?.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // Above the root there is nothing: `/..` is `/`.
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    Some(resolved)
}

/// The 0-based line a fragment of the form `L10`, `L10-L20` or `L10C4` names.
pub(crate) fn line_of_fragment(fragment: &str) -> Option<usize> {
    let rest = fragment
        .strip_prefix('L')
        .or_else(|| fragment.strip_prefix('l'))?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let after = &rest[digits..];
    let known_tail = after.is_empty()
        || after.starts_with('-')
        || after.starts_with('C')
        || after.starts_with('c');
    if digits == 0 || !known_tail {
        return None;
    }
    // No file has a line whose number is too large to parse.
    let line: usize = rest[..digits].parse().ok()?;
    Some(line.saturating_sub(1))
}

/// The 0-based line of the heading with anchor `anchor` in the Markdown `source`.
pub(crate) fn line_of_anchor(source: &str, anchor: &str) -> Option<usize> {
    let document = markdown::parse(source);
    let path = document.resolve_anchor(anchor)?;
    Some(document.block(&path)?.span.start_line)
}

/// A remote image and how far its download is.
#[derive(Clone, PartialEq)]
enum RemoteImage {
    Loading,
    Loaded(Rc<Vec<u8>>),
    Failed,
}

/// The remote images of a view, each fetched once.
#[derive(Clone)]
pub(crate) struct RemoteImages {
    /// The signals of the images live in it.
    cx: Scope,
    known: Rc<RefCell<HashMap<String, RwSignal<RemoteImage>>>>,
}

impl RemoteImages {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            cx,
            known: Rc::default(),
        }
    }

    /// The image at `url`, which is fetched if it is not known. Tracked: the image is built again
    /// when the download ends.
    pub(crate) fn load(&self, url: &str) -> Option<ImageSource> {
        let known = self.known.borrow().get(url).copied();
        let image = known.unwrap_or_else(|| {
            let image = fetch_remote_image(self.cx, url.to_string());
            self.known.borrow_mut().insert(url.to_string(), image);
            image
        });
        match image.get() {
            RemoteImage::Loaded(bytes) => {
                Some(ImageSource::Bytes(bytes.as_ref().clone()))
            }
            RemoteImage::Loading | RemoteImage::Failed => None,
        }
    }
}

/// The image a destination names that is a file, at the place `find` gives for its path.
pub(crate) fn local_image(
    destination: &str,
    find: impl FnOnce(&str) -> Option<PathBuf>,
) -> Option<ImageSource> {
    let LinkTarget::File { path, .. } = markdown::classify_link(destination) else {
        return None;
    };
    let path = find(&path).filter(|path| path.is_file())?;
    Some(ImageSource::Path(path))
}

/// The callbacks of a Markdown view of this application.
///
/// `cx` is the scope of the view: the signals of remote images live in it. `base_dir` is the
/// folder relative links and images are resolved in.
pub fn markdown_callbacks(
    cx: Scope,
    common: &Rc<CommonData>,
    base_dir: Option<PathBuf>,
) -> MarkdownCallbacks {
    let config = common.config;
    let on_link = {
        let common = common.clone();
        let base_dir = base_dir.clone();
        move |target: LinkTarget, link: &markdown::Link| {
            follow_link(&common, base_dir.as_deref(), &target, &link.destination);
        }
    };
    let remote = RemoteImages::new(cx);
    let load_image = move |destination: &str| {
        if is_remote_image(destination) {
            return remote.load(destination);
        }
        local_image(destination, |path| resolve_path(path, base_dir.as_deref()))
    };
    MarkdownCallbacks::new()
        .on_link(on_link)
        .highlight_code(move |language, code| {
            config.with(|config| highlight_code(config, language, code))
        })
        .load_image(load_image)
        .copy_text(|text| SystemClipboard::new().put_string(text))
}

/// Whether an image destination is fetched over the network.
pub(crate) fn is_remote_image(destination: &str) -> bool {
    let lower = destination.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Starts the download of the image at `url` on a thread of its own, through the application's
/// HTTP client, and returns the signal that follows it.
fn fetch_remote_image(cx: Scope, url: String) -> RwSignal<RemoteImage> {
    let image = cx.create_rw_signal(RemoteImage::Loading);
    let send = cx.create_sender(move |result: anyhow::Result<Vec<u8>>| {
        let loaded = match result {
            Ok(bytes) => RemoteImage::Loaded(Rc::new(bytes)),
            Err(err) => {
                // The alternative text is shown in place of the image.
                proxy::log_network_error(&err);
                RemoteImage::Failed
            }
        };
        if image.try_get_untracked().is_some() {
            image.set(loaded);
        }
    });
    std::thread::spawn(move || send(download_image(&url)));
    image
}

/// The bytes of the image at `url`.
fn download_image(url: &str) -> anyhow::Result<Vec<u8>> {
    let response = proxy::get_url(url, None)?;
    if !response.status().is_success() {
        anyhow::bail!("image {url}: the server answered {}", response.status());
    }
    let bytes = response.bytes()?;
    if bytes.len() > MAX_REMOTE_IMAGE_BYTES {
        anyhow::bail!("image {url}: {} bytes is too large to show", bytes.len());
    }
    Ok(bytes.to_vec())
}

/// Does what a click on a link does: opens a web URL with the system, a file in the editor.
fn follow_link(
    common: &CommonData,
    base_dir: Option<&Path>,
    target: &LinkTarget,
    destination: &str,
) {
    match resolve_link(target, base_dir) {
        LinkAction::OpenUri(uri) => {
            common
                .internal_command
                .send(InternalCommand::OpenWebUri { uri });
        }
        LinkAction::OpenFile { path, place } => {
            if !path.is_file() {
                tracing::debug!(
                    "markdown link {destination:?}: {} is not a file",
                    path.display()
                );
                return;
            }
            let line = match place {
                FilePlace::None => None,
                FilePlace::Line(line) => Some(line),
                FilePlace::Anchor(anchor) => anchor_line_in_file(&path, &anchor),
            };
            common
                .internal_command
                .send(InternalCommand::JumpToLocation {
                    location: EditorLocation {
                        path,
                        position: line.map(EditorPosition::Line),
                        scroll_offset: None,
                        ignore_unconfirmed: false,
                        same_editor_tab: false,
                    },
                });
        }
        LinkAction::Nothing => {
            if !matches!(target, LinkTarget::Anchor { .. }) {
                tracing::debug!("markdown link {destination:?} is not opened");
            }
        }
    }
}

/// The line of the heading `anchor` in the Markdown file at `path`.
fn anchor_line_in_file(path: &Path, anchor: &str) -> Option<usize> {
    if !is_markdown_path(path) {
        return None;
    }
    match std::fs::read_to_string(path) {
        Ok(source) => line_of_anchor(&source, anchor),
        Err(err) => {
            tracing::debug!(
                "markdown link: {} cannot be read for its anchor: {err}",
                path.display()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use floem::peniko::Color;
    use language::language::LapceLanguage;
    use markdown::classify_link;

    use super::{
        FilePlace, LinkAction, ThemeInputs, is_dark, line_of_anchor,
        line_of_fragment, resolve_link, resolve_path, theme_from,
    };

    fn inputs(background: Color, foreground: Color) -> ThemeInputs {
        ThemeInputs {
            background,
            foreground,
            dim: Color::from_rgb8(1, 1, 1),
            link: Color::from_rgb8(2, 2, 2),
            border: Color::from_rgb8(3, 3, 3),
            blockquote: Color::from_rgb8(4, 4, 4),
            error: Color::from_rgb8(5, 5, 5),
            warning: Color::from_rgb8(6, 6, 6),
            added: Color::from_rgb8(7, 7, 7),
            accent: Color::from_rgb8(8, 8, 8),
            selection: Color::from_rgb8(9, 9, 9),
            prose_font_family: "Inter, sans-serif".to_string(),
            prose_font_size: 13.0,
            code_font_family: "Fira Code".to_string(),
            code_font_size: 15.0,
        }
    }

    #[test]
    fn the_theme_takes_the_colours_of_the_application() {
        let background = Color::from_rgb8(0x20, 0x20, 0x20);
        let foreground = Color::from_rgb8(0xE0, 0xE0, 0xE0);
        let inputs = inputs(background, foreground);
        let theme = theme_from(&inputs);
        assert!(theme.dark);
        assert_eq!(theme.background, background);
        assert_eq!(theme.text, foreground);
        assert_eq!(theme.heading, foreground);
        assert_eq!(theme.code_text, foreground);
        assert_eq!(theme.dim_text, inputs.dim);
        assert_eq!(theme.link, inputs.link);
        assert_eq!(theme.table_border, inputs.border);
        assert_eq!(theme.rule, inputs.border);
        assert_eq!(theme.blockquote_bar, inputs.border);
        assert_eq!(theme.blockquote_text, inputs.blockquote);
        assert_eq!(theme.error, inputs.error);
        assert_eq!(theme.selection, inputs.selection);
        assert_eq!(theme.alerts.note, inputs.link);
        assert_eq!(theme.alerts.tip, inputs.added);
        assert_eq!(theme.alerts.important, inputs.accent);
        assert_eq!(theme.alerts.warning, inputs.warning);
        assert_eq!(theme.alerts.caution, inputs.error);
        // Between the background and the text, near the background.
        let raised = theme.code_block_background.to_rgba8();
        assert!(raised.r > 0x20 && raised.r < 0x40, "{raised:?}");
        assert_eq!(theme.table_header_background, theme.code_block_background);
    }

    #[test]
    fn the_theme_takes_the_fonts_of_the_application() {
        let theme = theme_from(&inputs(Color::WHITE, Color::BLACK));
        assert!(!theme.dark);
        assert_eq!(theme.prose_font_family, "Inter, sans-serif");
        assert_eq!(theme.monospace_font_family, "Fira Code");
        assert_eq!(theme.font_size, 13.0);
        // Code is shown at the editor's size, whatever the prose size.
        assert!((theme.code_font_size(theme.font_size) - 15.0).abs() < 0.001);
    }

    #[test]
    fn unusable_fonts_fall_back_to_the_defaults() {
        let mut inputs = inputs(Color::WHITE, Color::BLACK);
        inputs.prose_font_size = 0.0;
        inputs.code_font_size = f32::NAN;
        inputs.code_font_family = "  ".to_string();
        let theme = theme_from(&inputs);
        let base = markdown_view::MarkdownTheme::light();
        assert_eq!(theme.font_size, base.font_size);
        assert_eq!(theme.code_font_scale, base.code_font_scale);
        assert_eq!(theme.monospace_font_family, base.monospace_font_family);
    }

    #[test]
    fn darkness_is_judged_by_brightness() {
        assert!(is_dark(Color::BLACK));
        assert!(is_dark(Color::from_rgb8(0x28, 0x2C, 0x34)));
        assert!(!is_dark(Color::WHITE));
        assert!(!is_dark(Color::from_rgb8(0xFA, 0xFA, 0xFA)));
    }

    #[test]
    fn a_code_block_names_its_language_by_name_or_extension() {
        assert_eq!(LapceLanguage::from_tag("rust"), Some(LapceLanguage::Rust));
        assert_eq!(LapceLanguage::from_tag("Rust"), Some(LapceLanguage::Rust));
        assert_eq!(LapceLanguage::from_tag("rs"), Some(LapceLanguage::Rust));
        assert_eq!(
            LapceLanguage::from_tag("rust,ignore"),
            Some(LapceLanguage::Rust)
        );
        assert_eq!(LapceLanguage::from_tag("md"), Some(LapceLanguage::Markdown));
        assert_eq!(LapceLanguage::from_tag(""), None);
        assert_eq!(LapceLanguage::from_tag("no-such-language"), None);
    }

    fn resolve(destination: &str, base_dir: Option<&str>) -> LinkAction {
        resolve_link(&classify_link(destination), base_dir.map(Path::new))
    }

    fn file(path: &str, place: FilePlace) -> LinkAction {
        LinkAction::OpenFile {
            path: PathBuf::from(path),
            place,
        }
    }

    #[test]
    fn web_links_are_opened_by_the_system() {
        assert_eq!(
            resolve("https://example.com/a?b#c", Some("/work")),
            LinkAction::OpenUri("https://example.com/a?b#c".to_string())
        );
        assert_eq!(
            resolve("mailto:someone@example.com", None),
            LinkAction::OpenUri("mailto:someone@example.com".to_string())
        );
        assert_eq!(
            resolve("//example.com/page", None),
            LinkAction::OpenUri("https://example.com/page".to_string())
        );
    }

    // The paths are written as on Unix.
    #[test]
    fn file_links_are_resolved_in_the_folder_of_the_document() {
        assert_eq!(
            resolve("other.md", Some("/work/docs")),
            file("/work/docs/other.md", FilePlace::None)
        );
        assert_eq!(
            resolve("../src/./main.rs", Some("/work/docs")),
            file("/work/src/main.rs", FilePlace::None)
        );
        assert_eq!(
            resolve("/etc/hosts", Some("/work/docs")),
            file("/etc/hosts", FilePlace::None)
        );
        assert_eq!(
            resolve("a%20b.md", Some("/work")),
            file("/work/a b.md", FilePlace::None)
        );
        assert_eq!(
            resolve("file:///tmp/notes.md", None),
            file("/tmp/notes.md", FilePlace::None)
        );
        assert_eq!(
            resolve("../../../../x.md", Some("/work")),
            file("/x.md", FilePlace::None)
        );
    }

    // The paths are written as on Unix.
    #[test]
    fn a_fragment_names_a_line_or_a_heading() {
        assert_eq!(
            resolve("main.rs#L10", Some("/work")),
            file("/work/main.rs", FilePlace::Line(9))
        );
        assert_eq!(
            resolve("main.rs#L10-L20", Some("/work")),
            file("/work/main.rs", FilePlace::Line(9))
        );
        assert_eq!(
            resolve("guide.md#install", Some("/work")),
            file("/work/guide.md", FilePlace::Anchor("install".to_string()))
        );
        assert_eq!(
            resolve("guide.md#", Some("/work")),
            file("/work/guide.md", FilePlace::None)
        );
    }

    #[test]
    fn links_the_application_does_not_open() {
        // The view scrolls to anchors of its own document.
        assert_eq!(resolve("#install", Some("/work")), LinkAction::Nothing);
        assert_eq!(resolve("", Some("/work")), LinkAction::Nothing);
        assert_eq!(
            resolve("javascript:alert(1)", Some("/work")),
            LinkAction::Nothing
        );
        assert_eq!(resolve("tel:+420123", Some("/work")), LinkAction::Nothing);
        // An untitled document has no folder to resolve a relative path in.
        assert_eq!(resolve("other.md", None), LinkAction::Nothing);
    }

    #[test]
    fn line_fragments() {
        assert_eq!(line_of_fragment("L1"), Some(0));
        assert_eq!(line_of_fragment("L42"), Some(41));
        assert_eq!(line_of_fragment("l7"), Some(6));
        assert_eq!(line_of_fragment("L10-L20"), Some(9));
        assert_eq!(line_of_fragment("L10C4"), Some(9));
        assert_eq!(line_of_fragment("L0"), Some(0));
        assert_eq!(line_of_fragment("L"), None);
        assert_eq!(line_of_fragment("Layout"), None);
        assert_eq!(line_of_fragment("L10n"), None);
        assert_eq!(line_of_fragment("install"), None);
    }

    // The paths are written as on Unix.
    #[test]
    fn paths_are_made_absolute_without_dots() {
        assert_eq!(
            resolve_path("a/../b/./c.png", Some(Path::new("/work"))),
            Some(PathBuf::from("/work/b/c.png"))
        );
        assert_eq!(resolve_path("c.png", None), None);
        assert_eq!(resolve_path("", Some(Path::new("/work"))), None);
        assert_eq!(resolve_path("/abs/c.png", None), Some("/abs/c.png".into()));
    }

    /// The paragraphs of escaped plain text as the Markdown views show them.
    fn shown(plain: &str) -> Vec<String> {
        let document = markdown::parse(&app_types::hover::escape_markdown(plain));
        let footnotes = markdown_view::FootnoteNumbers::collect(&document);
        document
            .blocks
            .iter()
            .map(|block| match &block.kind {
                markdown::BlockKind::Paragraph(inlines) => {
                    markdown_view::flatten_text(inlines, &footnotes).text
                }
                other => panic!("plain text became {other:?}"),
            })
            .collect()
    }

    #[test]
    fn escaped_plain_text_is_shown_as_written() {
        for plain in [
            "# not a heading",
            "*stars* and _lines_ and `ticks`",
            "1. not a list",
            "- not a list either",
            "> not a quote",
            "a | b",
            "<b>not html</b> &amp; [not](a link)",
            "---",
            "https://example.com/a_b",
        ] {
            assert_eq!(shown(plain), [plain], "{plain}");
        }
        assert_eq!(shown("one\ntwo"), ["one\ntwo"]);
        assert_eq!(shown("one\n\ntwo"), ["one", "two"]);
        // Indentation is kept, as spaces that do not break.
        assert_eq!(
            shown("fn main() {\n    body\n}"),
            ["fn main() {\n\u{a0}\u{a0}\u{a0}\u{a0}body\n}"]
        );
    }

    #[test]
    fn a_heading_anchor_gives_its_line() {
        let source = "# Title\n\ntext\n\n## Install it\n\nmore\n";
        assert_eq!(line_of_anchor(source, "install-it"), Some(4));
        assert_eq!(line_of_anchor(source, "title"), Some(0));
        assert_eq!(line_of_anchor(source, "missing"), None);
    }
}
