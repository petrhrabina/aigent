//! The marks of changed lines in the margin of the editor. The backend compares the text with the last
//! commit, in the background and after a pause in the writing. Until it answers, the kit moves the
//! marks with their lines.

use std::ops::Range;
use std::time::Duration;

use domain::CopyError;
use git::LineChange;
use gpui_kit::component::input::{GutterDecoration, GutterDecorationCollection};
use gpui_kit::component::{ActiveTheme, Rope, RopeExt};
use gpui_kit::{App, AppContext, Context, Entity, Task, component};

use crate::{Document, Link};

/// How long the text has to stay the same before it is compared.
const PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Added,
    Changed,
    Removed,
}

#[derive(Default)]
pub(crate) struct Changes {
    marks: GutterDecorationCollection,
    kinds: Vec<Kind>,
    look: Look,
    /// It is told only once that the text cannot be compared.
    has_failed: bool,
}

#[derive(Default)]
enum Look {
    #[default]
    None,
    /// The pause runs, a new change begins it anew.
    Waits { _task: Task<()> },
    /// The backend compares. `again` when it is to do it once more: ending it would mean that with
    /// changes that come fast there is never an answer.
    Runs { _task: Task<()>, again: bool },
}

impl Changes {
    /// The place for the marks is there from the start, or the text would move with the first one.
    pub fn begin(
        &mut self,
        editor: &Entity<component::input::EditorState>,
        cx: &mut App,
    ) {
        self.marks = editor.update(cx, |editor, cx| {
            editor.create_gutter_decorations_collection(Vec::new(), cx)
        });
    }
}

impl Document {
    /// Compares the text with the last commit after a pause.
    pub(crate) fn look_at_changes_soon(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            return;
        }
        if let Look::Runs { again, .. } = &mut self.changes.look {
            *again = true;
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let looks = this.update(cx, |this, cx| {
                this.changes.look = Look::None;
                this.look_at_changes(cx);
            });
            if let Err(error) = looks {
                tracing::debug!(%error, "a document was closed before it was compared");
            }
        });
        self.changes.look = Look::Waits { _task: task };
    }

    /// Compares the text with the last commit, which can be another one now.
    pub fn look_at_changes(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() || self.disk.too_large().is_some() {
            return;
        }
        if let Look::Runs { again, .. } = &mut self.changes.look {
            *again = true;
            return;
        }
        // One that is being opened again is looked at when the next change comes.
        let Link::Open(copy) = &self.copy else {
            return;
        };
        let Ok(answer) = copy.changes() else {
            return;
        };
        let revision = self.history.revision();
        let task = cx.spawn(async move |this, cx| {
            let changes = cx.background_spawn(async move { answer() }).await;
            let taken = this.update(cx, |this, cx| {
                let look = std::mem::take(&mut this.changes.look);
                this.take_changes(changes, revision, cx);
                if matches!(look, Look::Runs { again: true, .. }) {
                    this.look_at_changes_soon(cx);
                }
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "a document was closed while it was compared");
            }
        });
        self.changes.look = Look::Runs {
            _task: task,
            again: false,
        };
    }

    fn take_changes(
        &mut self,
        changes: Result<Option<Vec<LineChange>>, CopyError>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let changes = match changes {
            Ok(changes) => changes.unwrap_or_default(),
            Err(error) => {
                if !std::mem::replace(&mut self.changes.has_failed, true) {
                    tracing::warn!(
                        path = %self.path, ?error,
                        "the text cannot be compared with the last commit"
                    );
                }
                return;
            }
        };
        self.changes.has_failed = false;
        let Some((editor, _)) = &self.editor else {
            return;
        };
        // The next look is under way then, and the lines are of another text.
        if revision != self.history.revision() || editor.read(cx).is_composing() {
            return;
        }
        let text = editor.read(cx).text().clone();
        let (ranges, kinds): (Vec<_>, Vec<_>) = changes
            .iter()
            .map(|change| (range_of(change, &text), kind_of(change)))
            .unzip();
        if kinds == self.changes.kinds && ranges == self.changes.marks.get_ranges(cx)
        {
            return;
        }
        let theme = cx.theme();
        let colours = [theme.success, theme.warning, theme.danger];
        let marks = ranges.into_iter().zip(&kinds).map(|(range, kind)| {
            GutterDecoration::new(range).with_color(match kind {
                Kind::Added => colours[0],
                Kind::Changed => colours[1],
                Kind::Removed => colours[2],
            })
        });
        self.changes.marks.set(marks.collect(), cx);
        self.changes.kinds = kinds;
        self.refresh(cx);
    }

    pub(crate) fn has_changes(&self) -> bool {
        !self.changes.kinds.is_empty()
    }

    /// The line of the next change after `line`, or of the one before it. After the last one comes the
    /// first. Lines count from zero.
    pub fn change_near(
        &self,
        line: usize,
        is_next: bool,
        cx: &App,
    ) -> Option<usize> {
        let (editor, _) = self.editor.as_ref()?;
        let text = editor.read(cx).text();
        let last = text.lines_len().saturating_sub(1);
        let ranges = self.changes.marks.get_ranges(cx).into_iter();
        let lines = ranges.map(|range| {
            let start = text.offset_to_point(range.start.min(text.len()));
            start.row.min(last)
        });
        let mut lines: Vec<_> = lines.collect();
        lines.sort_unstable();
        if is_next {
            let next = lines.iter().find(|it| **it > line);
            next.or(lines.first()).copied()
        } else {
            let before = lines.iter().rev().find(|it| **it < line);
            before.or(lines.last()).copied()
        }
    }

    /// The changes as they are marked now: the kind and the range of bytes.
    pub fn marked_changes(&self, cx: &App) -> Vec<(char, Range<usize>)> {
        let kinds = self.changes.kinds.iter().map(|kind| match kind {
            Kind::Added => '+',
            Kind::Changed => '~',
            Kind::Removed => '-',
        });
        kinds.zip(self.changes.marks.get_ranges(cx)).collect()
    }
}

fn kind_of(change: &LineChange) -> Kind {
    match (change.count, change.removed) {
        (0, _) => Kind::Removed,
        (_, 0) => Kind::Added,
        _ => Kind::Changed,
    }
}

/// The lines in bytes. That of removed ones is empty, at the break where they were.
fn range_of(change: &LineChange, text: &Rope) -> Range<usize> {
    let start_of = |line: usize| {
        if line < text.lines_len() {
            text.line_start_offset(line)
        } else {
            text.len()
        }
    };
    start_of(change.start)..start_of(change.start + change.count)
}
