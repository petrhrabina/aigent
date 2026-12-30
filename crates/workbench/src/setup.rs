//! What the user has set up reaches the window here: the look, the keys, and the commands for both.

use gpui_kit::component::{ThemeRegistry, WindowExt};
use gpui_kit::{
    Action, App, ClipboardItem, Context, Div, Entity, Global, SharedString, Window,
};
use settings::{File, KeyRow, Preferences, Problem, ThemeChoice};
use settings_view::CommandKey;
use window::WindowState;

use crate::actions::{
    self, CloseWindow, CopyPath, FocusEditor, Minimize, NextTab, OpenKeymapFile,
    OpenSettings, OpenSettingsFile, PreviousTab, Quit, ShowAbout, ShowInFinder,
    ShowLog, ShowThemesFolder, StopThread, ToggleFullScreen, ZoomIn, ZoomOut,
    ZoomReset, ZoomWindow,
};
use crate::palette::ThemeRow;
use crate::{Workbench, keymap};

/// The version that is in the window About.
struct Version(SharedString);

impl Global for Version {}

/// Says which version this is. Only the application itself is built again with each one.
pub fn set_version(version: &'static str, cx: &mut App) {
    cx.set_global(Version(version.into()));
}

/// What the window has taken from the settings.
#[derive(Default)]
pub(crate) struct Setup {
    keys: Vec<KeyRow>,
    /// What is wrong with them, beyond what the file itself says.
    key_mistakes: Vec<Problem>,
    /// The user goes through the themes in the palette, one of them is seen.
    is_previewing: bool,
}

impl Workbench {
    fn preferences(&self, cx: &App) -> Entity<Preferences> {
        self.state.read(cx).preferences().clone()
    }

    /// Is called once, from `new`.
    pub(crate) fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ui::wear(&self.state.read(cx).settings(cx).clone(), cx);
        cx.observe_window_appearance(window, |_, _, cx| ui::system_changed(cx))
            .detach();
        cx.observe_global_in::<ThemeRegistry>(window, |this, _, cx| {
            this.tell_theme_mistakes(cx);
        })
        .detach();
        // What is wrong is told only once the window can show it.
        cx.defer_in(window, |this, _, cx| {
            this.preferences(cx)
                .update(cx, Preferences::tell_mistakes_of_settings);
            this.load_keys(cx);
            this.follow_settings(cx);
        });
    }

    /// Is called with each change of the state.
    pub(crate) fn follow_settings(&mut self, cx: &mut Context<Self>) {
        if self.preferences(cx).read(cx).configuration().keys != self.setup.keys {
            self.load_keys(cx);
        }
        self.tell_key_mistakes_of_file(cx);
        if !self.setup.is_previewing {
            ui::wear(&self.state.read(cx).settings(cx).clone(), cx);
            self.tell_theme_mistakes(cx);
        }
    }

    fn load_keys(&mut self, cx: &mut Context<Self>) {
        let configuration = self.preferences(cx).read(cx).configuration().clone();
        self.setup.keys.clone_from(&configuration.keys);
        self.setup.key_mistakes = keymap::load(&self.setup.keys, cx);
        cx.notify();
    }

    fn tell_key_mistakes_of_file(&mut self, cx: &mut Context<Self>) {
        let configuration = self.preferences(cx).read(cx).configuration().clone();
        let of_file = configuration.keys_problems.iter();
        // The lines of the old text are not those of the broken one.
        let of_keys = if configuration.are_keys_old {
            &[][..]
        } else {
            self.setup.key_mistakes.as_slice()
        };
        let mut problems: Vec<_> = of_file.chain(of_keys).collect();
        problems.sort_by_key(|it| it.line);
        let mistakes = problems.iter().map(ToString::to_string).collect();
        self.tell("keymap.toml", mistakes, cx);
    }

    fn tell_theme_mistakes(&mut self, cx: &mut Context<Self>) {
        if !self.setup.is_previewing {
            self.tell("the themes", ui::theme_mistakes(cx), cx);
        }
    }

    fn tell(&self, of: &'static str, mistakes: Vec<String>, cx: &mut Context<Self>) {
        self.preferences(cx)
            .update(cx, |it, cx| it.tell_mistakes(of, mistakes, cx));
    }

    /// Shows the window in the theme, until the user chooses one or leaves the palette.
    pub(crate) fn preview_theme(&mut self, row: &ThemeRow, cx: &mut Context<Self>) {
        // The list can tell of its last step after it was closed.
        if self.palette.is_none() {
            return;
        }
        self.setup.is_previewing = true;
        let mut settings = self.state.read(cx).settings(cx).as_ref().clone();
        let window = &mut settings.window;
        if row.is_dark {
            window.theme = ThemeChoice::Dark;
            window.dark_theme = row.name.to_string();
        } else {
            window.theme = ThemeChoice::Light;
            window.light_theme = row.name.to_string();
        }
        ui::wear(&settings.into(), cx);
    }

    pub(crate) fn end_preview(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.setup.is_previewing) {
            ui::wear(&self.state.read(cx).settings(cx).clone(), cx);
        }
    }

    /// The commands of the settings and of the window itself.
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each command, and all it does is to name its call"
    )]
    pub(crate) fn with_setup_actions(&self, root: Div, cx: &Context<Self>) -> Div {
        fn on_state<A: Action + Default>(
            this: &Workbench,
            root: Div,
            act: impl Fn(&mut WindowState, &mut Context<WindowState>) + 'static,
            cx: &Context<Workbench>,
        ) -> Div {
            let act = move |this: &mut Workbench,
                            _: &mut Window,
                            cx: &mut Context<Workbench>| {
                this.state.update(cx, |state, cx| act(state, cx));
            };
            this.on::<A>(root, act, cx)
        }
        let root =
            on_state::<OpenSettings>(self, root, WindowState::open_settings, cx);
        let file = |file| {
            move |state: &mut WindowState, cx: &mut Context<WindowState>| {
                state.open_file_of_settings(file, cx);
            }
        };
        let root =
            on_state::<OpenSettingsFile>(self, root, file(File::Settings), cx);
        let root = on_state::<OpenKeymapFile>(self, root, file(File::Keys), cx);
        let zoom = |is_in| {
            move |state: &mut WindowState, cx: &mut Context<WindowState>| {
                let preferences = state.preferences().clone();
                preferences.update(cx, |it, cx| it.zoom(is_in, cx));
            }
        };
        let root = on_state::<ZoomIn>(self, root, zoom(Some(true)), cx);
        let root = on_state::<ZoomOut>(self, root, zoom(Some(false)), cx);
        let root = on_state::<ZoomReset>(self, root, zoom(None), cx);
        let root =
            on_state::<NextTab>(self, root, |it, cx| it.step_tab(true, cx), cx);
        let root =
            on_state::<PreviousTab>(self, root, |it, cx| it.step_tab(false, cx), cx);
        let stop = |state: &mut WindowState, cx: &mut Context<WindowState>| {
            if let Some(thread) = state.working_thread(cx).cloned()
                && let Some(threads) = state.threads()
            {
                threads.update(cx, |it, cx| it.stop(thread, cx));
            }
        };
        let root = on_state::<StopThread>(self, root, stop, cx);
        let root = on_state::<Quit>(self, root, WindowState::quit, cx);
        let root = on_state::<CloseWindow>(self, root, WindowState::quit, cx);
        let root = on_state::<ShowInFinder>(
            self,
            root,
            |state, cx| {
                state.note("show file in finder", "");
                if let Some(path) = state.active_path() {
                    cx.reveal_path(&path);
                }
            },
            cx,
        );
        let root = on_state::<CopyPath>(
            self,
            root,
            |state, cx| {
                state.note("copy path", "");
                if let Some(path) = state.active_path() {
                    let path = path.display().to_string();
                    cx.write_to_clipboard(ClipboardItem::new_string(path));
                }
            },
            cx,
        );
        let root = on_state::<ShowLog>(
            self,
            root,
            |state, cx| {
                state.note("show log", "");
                cx.reveal_path(state.diagnostics().run_file());
            },
            cx,
        );
        let root = on_state::<ShowThemesFolder>(
            self,
            root,
            |state, cx| {
                state.note("show themes folder", "");
                if let Some(folder) = ui::themes_folder(cx) {
                    cx.open_with_system(&folder);
                }
            },
            cx,
        );
        let root = self.on::<FocusEditor>(
            root,
            |this, window, cx| {
                this.file.clone().update(cx, |it, cx| it.focus(window, cx));
            },
            cx,
        );
        let root =
            self.on::<Minimize>(root, |_, window, _| window.minimize_window(), cx);
        let root =
            self.on::<ZoomWindow>(root, |_, window, _| window.zoom_window(), cx);
        let root = self.on::<ToggleFullScreen>(
            root,
            |_, window, _| window.toggle_fullscreen(),
            cx,
        );
        self.on::<ShowAbout>(root, |_, window, cx| show_about(window, cx), cx)
    }
}

fn show_about(window: &mut Window, cx: &mut App) {
    let version = cx.try_global::<Version>().map(|it| it.0.clone());
    let version = version.unwrap_or_else(|| "a build for tests".into());
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert.title("Aigent").description(format!(
            "Version {version}\nA code editor with terminals and Claude Code, based on Lapce."
        ))
    });
}

/// All commands with their keys, for the settings.
pub fn command_keys(window: &Window, cx: &App) -> Vec<CommandKey> {
    // They have no row in the palette: it opens the first one, and a request of Claude has buttons.
    let others = [
        ("Show All Commands", "aigent::OpenCommands"),
        ("Allow What Claude Asks for", "thread::AllowRequest"),
        ("Allow It Always", "thread::AllowRequestAlways"),
        ("Deny What Claude Asks for", "thread::DenyRequest"),
    ];
    let others = others.into_iter().filter_map(|(label, name)| {
        match cx.build_action(name, None) {
            Ok(action) => Some((label, action)),
            Err(error) => {
                tracing::error!(name, %error, "a command is not known");
                None
            }
        }
    });
    let commands = actions::commands().into_iter();
    let commands = commands.map(|(label, _, action)| (label, action));
    let keys = commands.chain(others).map(|(label, action)| CommandKey {
        label: label.into(),
        action: action.name().into(),
        key: keymap::key_of(action.as_ref(), None, window),
    });
    keys.collect()
}
