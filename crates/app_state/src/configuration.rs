//! The settings of the user: what holds now, a change of one, and the mistakes in the files that the
//! user writes by hand. The keys and the themes are up to the window, it only tells their mistakes here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use domain::{BackendError, ConfigurationFile, Result};
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, Task};
use serde_json::{Value, json};
use settings::Settings;

use crate::data::View;
use crate::loading::observe;
use crate::{AppState, NoticeLevel, update};

/// The pause after a change before it is written. A number that is being typed changes with each digit.
const WRITE_DELAY: Duration = Duration::from_millis(400);

/// More mistakes would not fit into a notification. The window of settings has all of them.
const TOLD: usize = 3;

const FORMAT_ON_SAVE: &str = "editor.format-on-save";
const ZOOM: &str = "window.zoom";
const THEME: &str = "window.theme";
const DARK_THEME: &str = "window.dark-theme";
const LIGHT_THEME: &str = "window.light-theme";

/// The changes that are on their way to the file.
#[derive(Default)]
pub(crate) struct Unwritten {
    /// By the key of the setting, `None` is the default value. They hold already.
    values: BTreeMap<&'static str, Option<Value>>,
    /// The pause before they are written.
    waiting: Option<Task<()>>,
    /// The end of the last write, the next one waits for it.
    last: Option<oneshot::Receiver<()>>,
}

type Written = Task<Option<BackendError>>;

impl AppState {
    /// The backend has other settings or keys.
    pub(crate) fn configuration_changed(&mut self, cx: &mut Context<Self>) {
        let configuration = self.backend.configuration();
        let mut settings = configuration.settings.clone();
        // What the user has changed since then goes over it.
        for (key, value) in &self.unwritten.values {
            match settings.with(key, value.as_ref()) {
                Ok(changed) => settings = changed,
                Err(error) => tracing::error!(key, error, "a setting is lost"),
            }
        }
        let before = &self.data.configuration.settings.files;
        let has_other_files = configuration.settings.files != *before;
        self.data.configuration = configuration;
        self.use_settings(settings, cx);
        if has_other_files && let Some(cwd) = self.data.cwd() {
            self.data.files_version += 1;
            self.files_changed(&cwd, cx);
        }
        self.tell_settings_mistakes(cx);
        self.changed(cx);
    }

    /// Of the files as they were read at the start. Is called once somebody listens.
    pub fn tell_settings_mistakes(&mut self, cx: &mut Context<Self>) {
        let problems = self.data.configuration.settings_problems.iter();
        let problems = problems.map(ToString::to_string).collect();
        self.tell_mistakes("settings.toml", problems, cx);
    }

    /// All that is wrong now in the files called `of`. The user is told when it is something else than the
    /// last time.
    pub fn tell_mistakes(
        &mut self,
        of: &'static str,
        mistakes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let known = self.data.mistakes.get(of).map_or(&[][..], Vec::as_slice);
        if known == mistakes {
            return;
        }
        for mistake in &mistakes {
            tracing::warn!(of, mistake, "a mistake in a file of the user");
        }
        if !mistakes.is_empty() {
            let mut lines: Vec<_> = mistakes.iter().take(TOLD).cloned().collect();
            if mistakes.len() > TOLD {
                lines.push(format!("and {} more", mistakes.len() - TOLD));
            }
            let title = format!("There is a mistake in {of}");
            self.show(NoticeLevel::Warning, &title, lines.join("\n"), cx);
        }
        self.data.mistakes.insert(of, mistakes);
        self.data.mistakes.retain(|_, it| !it.is_empty());
        self.changed(cx);
    }

    fn use_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if settings == *self.data.settings {
            return;
        }
        self.data.settings = Arc::new(settings);
        let delay = self.autosave();
        for file in self.data.files.values() {
            if let Some(document) = file.document.ready() {
                document.update(cx, |document, cx| document.set_autosave(delay, cx));
            }
        }
    }

    /// How long after the last letter a document wants to be saved.
    pub(crate) fn autosave(&self) -> Option<Duration> {
        let delay = self.data.settings.editor.autosave_delay;
        (delay > 0).then(|| Duration::from_millis(delay))
    }

    /// Changes one setting, `None` is its default. It holds at once and is in the file a while later.
    pub fn set_setting(
        &mut self,
        key: &'static str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let settings = match self.data.settings.with(key, value.as_ref()) {
            Ok(settings) => settings,
            Err(message) => {
                let title = "The setting was not changed";
                return self.show(NoticeLevel::Warning, title, message, cx);
            }
        };
        if settings == *self.data.settings {
            return;
        }
        self.note("change setting", key);
        self.unwritten.values.insert(key, value);
        self.use_settings(settings, cx);
        self.unwritten.waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WRITE_DELAY).await;
            update(&this, cx, Self::write_settings);
        }));
        self.changed(cx);
    }

    fn write_settings(&mut self, cx: &mut Context<Self>) {
        let written = self.unwritten.values.clone();
        let writing = self.writing_settings(cx);
        cx.spawn(async move |this, cx| {
            let error = writing.await;
            update(&this, cx, |this, cx| {
                // One that was changed again meanwhile waits for the next write.
                let values = &mut this.unwritten.values;
                values.retain(|key, value| written.get(key) != Some(value));
                if let Some(error) = error {
                    this.report("The settings were not saved", &error, cx);
                }
                // After an error it is again as the file has it.
                this.configuration_changed(cx);
            });
        })
        .detach();
    }

    /// Writes at once all that waits for it. The answer is the first error.
    pub(crate) fn writing_settings(&mut self, cx: &mut Context<Self>) -> Written {
        self.unwritten.waiting = None;
        let values = self.unwritten.values.clone();
        let (end, ended) = oneshot::channel();
        let before = self.unwritten.last.replace(ended);
        let backend = self.backend();
        cx.background_spawn(async move {
            if let Some(before) = before
                && before.await.is_err()
            {
                tracing::debug!(
                    "the write of settings before this one was given up"
                );
            }
            let written = values.iter().map(|(key, value)| {
                observe(backend.as_ref(), "set_setting", key, false, |it| {
                    it.set_setting(key, value.as_ref())
                })
            });
            // All are written, also after one that cannot be.
            let errors: Vec<_> = written.filter_map(Result::err).collect();
            if end.send(()).is_err() {
                tracing::trace!("no other write waits for this one");
            }
            errors.into_iter().next()
        })
    }

    /// Whether each save formats the file first.
    pub fn toggle_format_on_save(&mut self, cx: &mut Context<Self>) {
        let formats = !self.data.settings.editor.format_on_save;
        self.set_setting(FORMAT_ON_SAVE, Some(json!(formats)), cx);
        let (title, message) = match formats {
            true => (
                "Files are formatted on save",
                "Those whose language server can do it.",
            ),
            false => ("Files are saved as they are", "Nothing formats them."),
        };
        self.show(NoticeLevel::Success, title, message.into(), cx);
    }

    /// Makes all letters larger by a tenth, or smaller. `None` gives them back their size.
    pub fn zoom(&mut self, is_in: Option<bool>, cx: &mut Context<Self>) {
        let tenths = (self.data.settings.window.zoom * 10.).round();
        let tenths = match is_in {
            Some(true) => tenths + 1.,
            Some(false) => tenths - 1.,
            None => 10.,
        };
        // The limits of the setting.
        let zoom = tenths.clamp(5., 30.) / 10.;
        self.set_setting(ZOOM, Some(json!(zoom)), cx);
    }

    /// Has the theme on from now on. One of the other mode changes the mode as well.
    pub fn choose_theme(
        &mut self,
        name: String,
        is_dark: bool,
        is_dark_now: bool,
        cx: &mut Context<Self>,
    ) {
        let (key, mode) = match is_dark {
            true => (DARK_THEME, "dark"),
            false => (LIGHT_THEME, "light"),
        };
        self.set_setting(key, Some(json!(name)), cx);
        if is_dark != is_dark_now {
            self.set_setting(THEME, Some(json!(mode)), cx);
        }
    }

    /// Shows the settings in the center of the window.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.note("open settings", "");
        self.set_view(View::Settings);
        self.changed(cx);
    }

    /// Opens the file of the settings or of the keys in the editor, or without a workspace in the program
    /// that the system has for it.
    pub fn open_configuration_file(
        &mut self,
        file: ConfigurationFile,
        cx: &mut Context<Self>,
    ) {
        self.note("open a file of settings", format!("{file:?}"));
        let backend = self.backend();
        let looking = cx.background_spawn(async move {
            let params = format!("{file:?}");
            observe(
                backend.as_ref(),
                "configuration_file",
                &params,
                false,
                |it| it.configuration_file(file),
            )
        });
        cx.spawn(async move |this, cx| {
            let path = looking.await;
            update(&this, cx, |this, cx| match path {
                Ok(path) => this.open_personal_file(path, cx),
                Err(error) => this.report("The file cannot be opened", &error, cx),
            });
        })
        .detach();
    }

    fn open_personal_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match (path.to_str(), self.data.cwd()) {
            (Some(path), Some(_)) => self.open_file(path.to_string(), cx),
            _ => cx.open_with_system(&path),
        }
    }
}
