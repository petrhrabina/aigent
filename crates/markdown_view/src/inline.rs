//! Flattening of inline content into styled text runs.
//!
//! A paragraph is shown by one text view, so its inline tree is flattened
//! into one string with a list of non-overlapping styled runs and the byte
//! ranges of its links. Images cannot be placed inside a text layout; they
//! split the content into [`Segment`]s shown one below the other.

use std::{ops::Range, rc::Rc};

use markdown::{Image, Inline, Link, TextStyle};

use crate::key::FootnoteNumbers;

/// The formatting of one run of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InlineStyle {
    /// Inside `**strong**`.
    pub bold: bool,
    /// Inside `*emphasis*`.
    pub italic: bool,
    /// Inside `~~strikethrough~~`.
    pub strikethrough: bool,
    /// An inline code span.
    pub code: bool,
    /// Inline math. The run is the source of one formula, which is shown in
    /// monospace when it cannot be typeset.
    pub math: bool,
    /// Whether the math is of the larger, display kind (`$$...$$`).
    pub display: bool,
    /// Inside `<u>` or `<ins>`.
    pub underline: bool,
    /// Inside `<mark>`.
    pub highlight: bool,
    /// Inside `<small>`, `<sub>` or `<sup>`.
    pub small: bool,
    /// A footnote reference marker.
    pub footnote: bool,
    /// Index into [`InlineText::links`] of the link the run belongs to.
    pub link: Option<usize>,
}

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRun {
    /// Byte range of the run in [`InlineText::text`].
    pub range: Range<usize>,
    /// The style of the run.
    pub style: InlineStyle,
}

/// What a click on a link range does.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkAction {
    /// A Markdown link.
    Link(Rc<Link>),
    /// A footnote reference: go to the definition with this label.
    Footnote(String),
}

/// A clickable range of text.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSpan {
    /// Byte range of the link text in [`InlineText::text`].
    pub range: Range<usize>,
    /// What a click does.
    pub action: LinkAction,
}

/// Inline content without images, flattened to text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InlineText {
    /// The text as shown. Soft breaks are spaces, hard breaks are `\n`.
    pub text: String,
    /// The styled runs: sorted, non-overlapping and covering all of `text`.
    pub runs: Vec<StyledRun>,
    /// The links in `text`, sorted by position.
    pub links: Vec<LinkSpan>,
}

impl InlineText {
    /// Plain text without any formatting.
    pub fn plain(text: impl Into<String>) -> Self {
        let text = text.into();
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            vec![StyledRun {
                range: 0..text.len(),
                style: InlineStyle::default(),
            }]
        };
        Self {
            text,
            runs,
            links: Vec::new(),
        }
    }

    /// Index of the link whose text contains the byte at `index`.
    #[cfg(test)]
    pub(crate) fn link_at(&self, index: usize) -> Option<usize> {
        self.links
            .iter()
            .position(|link| link.range.contains(&index))
    }

    /// The text of the link with the given index.
    pub(crate) fn link_text(&self, link: usize) -> &str {
        self.links
            .get(link)
            .and_then(|link| self.text.get(link.range.clone()))
            .unwrap_or_default()
    }

    /// Whether there is nothing to show.
    pub(crate) fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn push(&mut self, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        match self.runs.last_mut() {
            Some(last)
                if last.style == style && !style.math && last.range.end == start =>
            {
                last.range.end = end;
            }
            _ => self.runs.push(StyledRun {
                range: start..end,
                style,
            }),
        }
    }

    /// Removes trailing whitespace, keeping runs and links consistent.
    fn trim_end(&mut self) {
        let len = self.text.trim_end().len();
        self.text.truncate(len);
        self.runs.retain_mut(|run| {
            run.range.end = run.range.end.min(len);
            run.range.start < run.range.end
        });
        for link in &mut self.links {
            link.range.end = link.range.end.min(len);
            link.range.start = link.range.start.min(link.range.end);
        }
    }
}

/// An image inside inline content.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineImage {
    /// The image.
    pub image: Image,
    /// The link the image is wrapped in, if any.
    pub link: Option<Rc<Link>>,
}

/// A piece of inline content that is shown by one view.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    /// Formatted text.
    Text(InlineText),
    /// One or more images that follow each other with only whitespace in
    /// between (a row of badges, for example).
    Images(Vec<InlineImage>),
}

/// Flattens inline content into segments of text and images.
///
/// Content without images yields exactly one [`Segment::Text`], or nothing
/// when it is empty.
pub fn flatten(inlines: &[Inline], footnotes: &FootnoteNumbers) -> Vec<Segment> {
    let mut flattener = Flattener {
        footnotes,
        segments: Vec::new(),
        current: InlineText::default(),
        actions: Vec::new(),
        row_ended: false,
    };
    flattener.walk(inlines, InlineStyle::default(), None);
    flattener.finish_text();
    flattener.segments
}

/// Flattens inline content into text only; images contribute their alt text.
pub fn flatten_text(inlines: &[Inline], footnotes: &FootnoteNumbers) -> InlineText {
    let mut text = InlineText::default();
    for segment in flatten(inlines, footnotes) {
        match segment {
            Segment::Text(part) => {
                if !text.text.is_empty()
                    && !text.text.ends_with(char::is_whitespace)
                    && !part.text.starts_with(char::is_whitespace)
                {
                    text.push(" ", InlineStyle::default());
                }
                let offset = text.text.len();
                let link_offset = text.links.len();
                text.text.push_str(&part.text);
                text.runs.extend(part.runs.into_iter().map(|mut run| {
                    run.range = run.range.start + offset..run.range.end + offset;
                    run.style.link = run.style.link.map(|link| link + link_offset);
                    run
                }));
                text.links.extend(part.links.into_iter().map(|mut link| {
                    link.range = link.range.start + offset..link.range.end + offset;
                    link
                }));
            }
            Segment::Images(images) => {
                for image in images {
                    if !text.text.is_empty()
                        && !text.text.ends_with(char::is_whitespace)
                    {
                        text.push(" ", InlineStyle::default());
                    }
                    text.push(&image.image.alt, InlineStyle::default());
                }
            }
        }
    }
    text.trim_end();
    text
}

struct Flattener<'a> {
    footnotes: &'a FootnoteNumbers,
    segments: Vec<Segment>,
    current: InlineText,
    /// The action of every link met so far. While flattening, the `link` of
    /// a run indexes this list; [`Self::finish_text`] turns it into an index
    /// into the links of the finished text.
    actions: Vec<LinkAction>,
    /// Whether a line break follows the images shown last: it ends their row
    /// and is not a line of the text after them.
    row_ended: bool,
}

impl Flattener<'_> {
    fn walk(
        &mut self,
        inlines: &[Inline],
        style: InlineStyle,
        link: Option<&Rc<Link>>,
    ) {
        // Recursion depth is bounded by the parser's nesting cap.
        for inline in inlines {
            match inline {
                Inline::Text(text) => self.current.push(text, style),
                Inline::Emphasis(children) => self.walk(
                    children,
                    InlineStyle {
                        italic: true,
                        ..style
                    },
                    link,
                ),
                Inline::Strong(children) => self.walk(
                    children,
                    InlineStyle {
                        bold: true,
                        ..style
                    },
                    link,
                ),
                Inline::Strikethrough(children) => self.walk(
                    children,
                    InlineStyle {
                        strikethrough: true,
                        ..style
                    },
                    link,
                ),
                Inline::Code(code) => self.current.push(
                    code,
                    InlineStyle {
                        code: true,
                        ..style
                    },
                ),
                Inline::Math { source, display } => self.current.push(
                    source,
                    InlineStyle {
                        math: true,
                        display: *display,
                        ..style
                    },
                ),
                Inline::Styled(look, children) => {
                    let mut style = style;
                    match look {
                        TextStyle::Underline => style.underline = true,
                        TextStyle::Highlight => style.highlight = true,
                        TextStyle::Small => style.small = true,
                    }
                    self.walk(children, style, link);
                }
                // A line does not start with the space.
                Inline::SoftBreak if self.current.text.is_empty() => {}
                Inline::SoftBreak => self.current.push(" ", style),
                Inline::HardBreak => {
                    let after_images = self.current.is_blank()
                        && matches!(self.segments.last(), Some(Segment::Images(_)));
                    if after_images && !self.row_ended {
                        self.row_ended = true;
                        self.current = InlineText::default();
                    } else {
                        self.current.push("\n", style);
                    }
                }
                Inline::Link(target) => {
                    let target = Rc::new(target.clone());
                    let style =
                        self.open_link(style, LinkAction::Link(target.clone()));
                    self.walk(&target.content, style, Some(&target));
                }
                Inline::FootnoteReference(label) => {
                    match self.footnotes.number(label) {
                        Some(number) => {
                            let style = self.open_link(
                                InlineStyle {
                                    footnote: true,
                                    ..style
                                },
                                LinkAction::Footnote(label.clone()),
                            );
                            self.current.push(&format!("[{number}]"), style);
                        }
                        None => self.current.push(&format!("[^{label}]"), style),
                    }
                }
                Inline::Image(image) => self.push_image(InlineImage {
                    image: image.clone(),
                    link: link.cloned(),
                }),
            }
        }
    }

    /// Registers a link and returns the style its runs carry.
    fn open_link(&mut self, style: InlineStyle, action: LinkAction) -> InlineStyle {
        self.actions.push(action);
        InlineStyle {
            link: Some(self.actions.len() - 1),
            ..style
        }
    }

    fn push_image(&mut self, image: InlineImage) {
        let same_row = !std::mem::take(&mut self.row_ended);
        if self.current.is_blank()
            && same_row
            && let Some(Segment::Images(images)) = self.segments.last_mut()
        {
            self.current = InlineText::default();
            images.push(image);
        } else {
            self.finish_text();
            self.segments.push(Segment::Images(vec![image]));
        }
    }

    fn finish_text(&mut self) {
        self.row_ended = false;
        let mut text = std::mem::take(&mut self.current);
        text.trim_end();
        let mut open: Option<usize> = None;
        for run in &mut text.runs {
            let Some(global) = run.style.link else {
                open = None;
                continue;
            };
            let Some(action) = self.actions.get(global) else {
                run.style.link = None;
                open = None;
                continue;
            };
            match text.links.last_mut() {
                Some(last)
                    if open == Some(global) && last.range.end == run.range.start =>
                {
                    last.range.end = run.range.end;
                }
                _ => text.links.push(LinkSpan {
                    range: run.range.clone(),
                    action: action.clone(),
                }),
            }
            open = Some(global);
            run.style.link = Some(text.links.len() - 1);
        }
        if !text.is_blank() {
            self.segments.push(Segment::Text(text));
        }
    }
}
