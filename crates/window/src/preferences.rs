//! What the window does about the settings: who has to know of a change, and where the user writes them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, Context, Entity};
use settings::{Event, File, Preferences, Settings};

use crate::data::View;
use crate::{NoticeLevel, WindowState, update};

/// More mistakes would not fit into a notification. The window of settings has all of them.
const TOLD: usize = 3;

impl WindowState {
    /// Has the settings hold everywhere, and tells of what is wrong with them.
    pub(crate) fn follow_preferences(
        preferences: &Entity<Preferences>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(preferences, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(preferences, |this, _, event, cx| match event {
            Event::Changed => this.use_settings(cx),
            Event::Mistakes { of, mistakes } => {
                let mut lines: Vec<_> =
                    mistakes.iter().take(TOLD).cloned().collect();
                if mistakes.len() > TOLD {
                    lines.push(format!("and {} more", mistakes.len() - TOLD));
                }
                let title = format!("There is a mistake in {of}");
                Self::show(NoticeLevel::Warning, &title, lines.join("\n"), cx);
            }
            Event::Refused(why) => {
                let title = "The setting was not changed";
                Self::show(NoticeLevel::Warning, title, why.clone(), cx);
            }
            Event::NotWritten(error) => {
                this.report("The settings were not saved", error, cx);
            }
        })
        .detach();
    }

    /// The settings with a change of them.
    #[must_use]
    pub fn preferences(&self) -> &Entity<Preferences> {
        &self.preferences
    }

    /// The settings that hold now.
    #[must_use]
    pub fn settings<'a>(&self, cx: &'a App) -> &'a Arc<Settings> {
        self.preferences.read(cx).settings()
    }

    /// Whether the user can change the settings.
    #[must_use]
    pub fn offers_settings(&self, cx: &App) -> bool {
        self.preferences.read(cx).are_offered()
    }

    fn use_settings(&mut self, cx: &mut Context<Self>) {
        self.leave_out(cx);
        self.use_autosave(cx);
        self.use_profiles(cx);
    }

    /// Has new threads made under the profiles and with the presets of the settings. Those that are there stay as
    /// they are.
    pub(crate) fn use_profiles(&self, cx: &mut Context<Self>) {
        let settings = self.settings(cx).clone();
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.set_settings(&settings.claude, cx));
        }
    }

    /// Has each file be saved so long after the last letter.
    pub(crate) fn use_autosave(&self, cx: &mut Context<Self>) {
        let delay = self.settings(cx).editor.autosave_delay;
        let delay = (delay > 0).then(|| Duration::from_millis(delay));
        if let Some(documents) = &self.documents {
            documents.update(cx, |it, cx| it.set_autosave(delay, cx));
        }
    }

    /// Whether each save formats the file first.
    pub fn toggle_format_on_save(&mut self, cx: &mut Context<Self>) {
        let preferences = self.preferences.clone();
        let formats = preferences.update(cx, Preferences::toggle_format_on_save);
        let (title, message) = if formats {
            (
                "Files are formatted on save",
                "Those whose language server can do it.",
            )
        } else {
            ("Files are saved as they are", "Nothing formats them.")
        };
        Self::show(NoticeLevel::Success, title, message.into(), cx);
    }

    /// Shows the settings in the center of the window.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.note("open settings", "");
        self.set_view(View::Settings);
        self.changed(cx);
    }

    /// Opens the file of the settings or of the keys in the editor, or without a workspace in the program
    /// that the system has for it.
    pub fn open_file_of_settings(&mut self, file: File, cx: &mut Context<Self>) {
        self.note("open a file of settings", format!("{file:?}"));
        let preferences = self.preferences.clone();
        let Some(looking) = preferences.update(cx, |it, cx| it.path(file, cx))
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let path = looking.await;
            update(&this, cx, |this, cx| match path {
                Ok(path) => this.open_personal_file(&path, cx),
                Err(error) => this.report("The file cannot be opened", &error, cx),
            });
        })
        .detach();
    }

    fn open_personal_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        match (path.to_str(), self.data.cwd()) {
            (Some(path), Some(_)) => self.open_file(path.to_string(), cx),
            _ => cx.open_with_system(path),
        }
    }
}
