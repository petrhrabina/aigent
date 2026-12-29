//! The difference of a file from the last commit, side by side or one under the other.
//!
//! `Diff` of the library draws it. It gets a patch with the whole file as its context and folds the
//! unchanged parts itself.

use app_state::{AppState, EditorTab, Loadable, Slot, TabKind};
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffMode, DiffState,
};
use gpui_kit::*;
use ui::{failed, loading, message};

pub struct DiffView {
    state: Entity<AppState>,
    /// `None` until the patch is loaded.
    diff: Option<Entity<DiffState>>,
    shown: Option<EditorTab>,
    mode: DiffMode,
    /// Why the patch cannot be shown.
    error: Option<String>,
}

impl DiffView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let data = state.read(cx);
            let tab = data.active_tab().filter(|tab| tab.kind == TabKind::Diff);
            match (tab, &data.diff) {
                (Some(tab), Loadable::Ready(patch)) => {
                    if this.diff.is_none() && this.error.is_none() {
                        let (tab, patch) = (tab.clone(), patch.clone());
                        this.open(tab, &patch, cx);
                    }
                }
                _ => {
                    this.diff = None;
                    this.shown = None;
                    this.error = None;
                }
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            diff: None,
            shown: None,
            mode: DiffMode::Split,
            error: None,
        }
    }

    fn open(&mut self, tab: EditorTab, patch: &str, cx: &mut Context<Self>) {
        match DiffFile::parse(patch) {
            Ok(files) => {
                let mode = self.mode;
                self.diff =
                    Some(cx.new(|cx| DiffState::new(files, cx).with_mode(mode)));
            }
            Err(error) => {
                let line = error.line();
                let reason = error.message().to_string();
                tracing::error!(
                    path = tab.path,
                    line,
                    reason,
                    "the patch cannot be parsed"
                );
                self.error = Some(format!(
                    "The patch cannot be shown: {reason} (line {line})"
                ));
            }
        }
        self.shown = Some(tab);
    }

    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    /// Side by side, or one under the other. It holds for the diffs opened later too.
    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        self.state.read(cx).note("diff mode", format!("{mode:?}"));
        self.mode = mode;
        if let Some(diff) = &self.diff {
            diff.update(cx, |diff, cx| diff.set_mode(mode, cx));
        }
        cx.notify();
    }
}

impl Render for DiffView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if let Loadable::Failed(error) = &self.state.read(cx).diff {
            let state = self.state.clone();
            return failed("retry-diff", error, move |_, _, cx| {
                state.update(cx, |state, cx| state.retry(Slot::Diff, cx));
            });
        }
        if let Some(error) = &self.error {
            return div()
                .p_4()
                .child(message(error.clone(), cx))
                .into_any_element();
        }
        let Some(diff) = &self.diff else {
            return loading(cx);
        };
        Diff::new(diff)
            .line_number(true)
            .syntax_highlight(true)
            // The name of the file is already on the tab and in the path above it.
            .header_visible(false)
            .change_indicator(DiffChangeIndicator::Bars)
            .size_full()
            .into_any_element()
    }
}
