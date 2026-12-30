//! What the window decides about the files of a folder: over which one the tools work.

use gpui_kit::{Context, Entity};

use crate::WindowState;

impl WindowState {
    /// Draws the files, and has their changes known to who keeps a list of them.
    pub(crate) fn follow_explorer(
        explorer: &Entity<explorer::Explorer>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(explorer, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(explorer, |this, _, changed, cx| {
            this.files_changed(&changed.0, cx);
        })
        .detach();
    }

    /// The files of the folder. `None` when the window cannot show any.
    #[must_use]
    pub fn explorer(&self) -> Option<&Entity<explorer::Explorer>> {
        self.explorer.as_ref()
    }

    /// Whether there is a folder whose files can be seen.
    #[must_use]
    pub fn offers_explorer(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.explorer.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// The tools work over another folder.
    pub(crate) fn show_files(&mut self, cx: &mut Context<Self>) {
        let cwd = self.data.cwd().filter(|_| self.offers_explorer());
        let left_out = self.settings(cx).files.left_out.clone();
        if let Some(explorer) = &self.explorer {
            explorer.update(cx, |it, cx| {
                it.set_left_out(left_out, cx);
                it.show(cwd, cx);
            });
        }
    }
}
