//! What holds now, a change of one setting, and the mistakes in the files that the user writes by hand.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Call, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use serde_json::{Value, json};

use crate::{Configuration, Error, File, Files, Settings};

/// The pause after a change before it is written. A number that is being typed changes with each digit.
const WRITE_DELAY: Duration = Duration::from_millis(400);

const FORMAT_ON_SAVE: &str = "editor.format-on-save";
const ZOOM: &str = "window.zoom";
const THEME: &str = "window.theme";
const DARK_THEME: &str = "window.dark-theme";
const LIGHT_THEME: &str = "window.light-theme";

/// What the settings say. That they are others is a `notify` too.
#[derive(Clone, Debug)]
pub enum Event {
    /// Some settings are others now.
    Changed,
    /// A file that the user writes by hand has mistakes that it did not have before.
    Mistakes {
        /// What the file is called.
        of: &'static str,
        /// All that are in it now.
        mistakes: Vec<String>,
    },
    /// The value is not one of the setting, and why.
    Refused(String),
    /// A change was not written, so it does not hold any more.
    NotWritten(Error),
}

/// The changes that are on their way to the file.
#[derive(Default)]
struct Unwritten {
    /// By the key of the setting, `None` is the default value. They hold already.
    values: BTreeMap<&'static str, Option<Value>>,
    /// The pause before they are written.
    waiting: Option<Task<()>>,
    /// The end of the last write, the next one waits for it.
    last: Option<oneshot::Receiver<()>>,
}

/// The settings that hold now. Those of the files, and over them what the user has just changed.
pub struct Preferences {
    /// `None` when the window has no files for them: the default ones hold.
    files: Option<Arc<dyn Files>>,
    configuration: Arc<Configuration>,
    settings: Arc<Settings>,
    mistakes: BTreeMap<&'static str, Vec<String>>,
    unwritten: Unwritten,
}

impl EventEmitter<Event> for Preferences {}

impl Preferences {
    /// With what the files say. Without `files` the default settings hold and nothing changes them.
    pub fn new(files: Option<Arc<dyn Files>>, cx: &mut Context<Self>) -> Self {
        let configuration = files.as_ref().map_or_default(|it| it.now());
        if let Some(files) = &files {
            let mut changed = files.changed();
            cx.spawn(async move |this, cx| {
                while changed.next().await.is_some() {
                    if this.update(cx, Self::read_again).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        Self {
            files,
            settings: Arc::new(configuration.settings.clone()),
            configuration,
            mistakes: BTreeMap::new(),
            unwritten: Unwritten::default(),
        }
    }

    // What there is

    /// Whether a setting can be changed.
    #[must_use]
    pub fn are_offered(&self) -> bool {
        self.files.is_some()
    }

    /// The settings that hold.
    #[must_use]
    pub fn settings(&self) -> &Arc<Settings> {
        &self.settings
    }

    /// The files as they were read the last time.
    #[must_use]
    pub fn configuration(&self) -> &Arc<Configuration> {
        &self.configuration
    }

    /// What is wrong in the files that the user writes by hand, by what they are called.
    #[must_use]
    pub fn mistakes(&self) -> &BTreeMap<&'static str, Vec<String>> {
        &self.mistakes
    }

    /// For the journal of problems: which settings are not the default ones.
    #[must_use]
    pub fn snapshot(&self) -> Value {
        json!(self.settings.different().collect::<Vec<_>>())
    }

    // The files

    /// They have other settings or keys.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        let Some(files) = &self.files else { return };
        let configuration = files.now();
        let mut settings = configuration.settings.clone();
        // What the user has changed since then goes over it.
        for (key, value) in &self.unwritten.values {
            match settings.with(key, value.as_ref()) {
                Ok(changed) => settings = changed,
                Err(error) => tracing::error!(key, error, "a setting is lost"),
            }
        }
        self.configuration = configuration;
        self.take(settings, cx);
        self.tell_mistakes_of_settings(cx);
        cx.notify();
    }

    /// Of the file of the settings as it was read at the start. Is called once somebody listens.
    pub fn tell_mistakes_of_settings(&mut self, cx: &mut Context<Self>) {
        let problems = self.configuration.settings_problems.iter();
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
        let known = self.mistakes.get(of).map_or(&[][..], Vec::as_slice);
        if known == mistakes {
            return;
        }
        for mistake in &mistakes {
            tracing::warn!(of, mistake, "a mistake in a file of the user");
        }
        if mistakes.is_empty() {
            self.mistakes.remove(of);
        } else {
            self.mistakes.insert(of, mistakes.clone());
            cx.emit(Event::Mistakes { of, mistakes });
        }
        cx.notify();
    }

    /// Where the file is, for the user to write in. It is made when it is not there.
    ///
    /// # Errors
    ///
    /// Those of [`Files::path`]. `None` when the window has no files.
    pub fn path(
        &self,
        file: File,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<PathBuf, Error>>> {
        let files = self.files.clone()?;
        Some(cx.background_spawn(async move {
            Call::new("settings", "path", &format!("{file:?}"))
                .observe(|| files.path(file))
        }))
    }

    // A change

    /// Changes one setting, `None` is its default. It holds at once and is in the file a while later.
    pub fn set(
        &mut self,
        key: &'static str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let settings = match self.settings.with(key, value.as_ref()) {
            Ok(settings) => settings,
            Err(message) => return cx.emit(Event::Refused(message)),
        };
        if settings == *self.settings || self.files.is_none() {
            return;
        }
        note("change setting", key);
        self.unwritten.values.insert(key, value);
        self.take(settings, cx);
        self.unwritten.waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WRITE_DELAY).await;
            if this.update(cx, Self::write).is_err() {
                tracing::debug!("a setting waited at the end of the window");
            }
        }));
        cx.notify();
    }

    fn take(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if settings != *self.settings {
            self.settings = Arc::new(settings);
            cx.emit(Event::Changed);
        }
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        let written = self.unwritten.values.clone();
        let writing = self.write_now(cx);
        cx.spawn(async move |this, cx| {
            let error = writing.await;
            let told = this.update(cx, |this, cx| {
                // One that was changed again meanwhile waits for the next write.
                let values = &mut this.unwritten.values;
                values.retain(|key, value| written.get(key) != Some(value));
                if let Some(error) = error {
                    cx.emit(Event::NotWritten(error));
                }
                // After an error it is again as the file has it.
                this.read_again(cx);
            });
            if told.is_err() {
                tracing::trace!("settings were written after the end of the window");
            }
        })
        .detach();
    }

    /// Writes at once all that waits for it, as for the end of the application. The answer is the first
    /// error.
    pub fn write_now(&mut self, cx: &mut Context<Self>) -> Task<Option<Error>> {
        self.unwritten.waiting = None;
        let values = self.unwritten.values.clone();
        let (end, ended) = oneshot::channel();
        let before = self.unwritten.last.replace(ended);
        let files = self.files.clone();
        cx.background_spawn(async move {
            if let Some(before) = before
                && before.await.is_err()
            {
                tracing::debug!(
                    "the write of settings before this one was given up"
                );
            }
            let files = files?;
            let written = values.iter().map(|(key, value)| {
                Call::new("settings", "set_setting", key)
                    .observe(|| files.set(key, value.as_ref()))
            });
            // All are written, also after one that cannot be.
            let errors: Vec<_> = written.filter_map(Result::err).collect();
            if end.send(()).is_err() {
                tracing::trace!("no other write waits for this one");
            }
            errors.into_iter().next()
        })
    }

    // What the commands change

    /// Whether each save formats the file first. Returns how it is now.
    pub fn toggle_format_on_save(&mut self, cx: &mut Context<Self>) -> bool {
        let formats = !self.settings.editor.format_on_save;
        self.set(FORMAT_ON_SAVE, Some(json!(formats)), cx);
        formats
    }

    /// Makes all letters larger by a tenth, or smaller. `None` gives them back their size.
    pub fn zoom(&mut self, is_in: Option<bool>, cx: &mut Context<Self>) {
        let tenths = (self.settings.window.zoom * 10.).round();
        let tenths = match is_in {
            Some(true) => tenths + 1.,
            Some(false) => tenths - 1.,
            None => 10.,
        };
        // The limits of the setting.
        let zoom = tenths.clamp(5., 30.) / 10.;
        self.set(ZOOM, Some(json!(zoom)), cx);
    }

    /// Has the theme on from now on. One of the other mode changes the mode as well.
    pub fn choose_theme(
        &mut self,
        name: &str,
        is_dark: bool,
        is_dark_now: bool,
        cx: &mut Context<Self>,
    ) {
        let (key, mode) = if is_dark {
            (DARK_THEME, "dark")
        } else {
            (LIGHT_THEME, "light")
        };
        self.set(key, Some(json!(name)), cx);
        if is_dark != is_dark_now {
            self.set(THEME, Some(json!(mode)), cx);
        }
    }
}
