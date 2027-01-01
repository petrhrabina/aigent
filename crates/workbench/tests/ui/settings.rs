//! The settings, the keys and the themes in the window, over the files that the mock keeps in memory.

use std::cell::RefCell;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{ClipboardItem, OwnedMenuItem, SharedString};
use plugin::{ListSource, PluginState};
use serde_json::json;
use thread::Mode;
use window::Notice;
use workbench::actions::{
    CopyPath, NextTab, OpenSettings, OpenThemes, PreviousTab, Quit, ZoomIn,
    ZoomReset,
};

use super::servers::open_files;
use super::*;

const TEXT: &str = "fn main() {\n\tone();\n}\n";

impl Test {
    /// The pause after a change in the window before it is written.
    fn wait_for_write(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        self.draw(cx);
    }

    pub(super) fn write_settings(&self, text: &str, cx: &mut TestAppContext) {
        self.world.write_settings(text);
        self.draw(cx);
    }

    fn write_keys(&self, text: &str, cx: &mut TestAppContext) {
        self.world.write_keys(text);
        self.draw(cx);
    }

    /// What is wrong in the files, by what the window calls them.
    fn mistakes(&self, of: &str, cx: &TestAppContext) -> Vec<String> {
        self.look(cx, |it, cx| {
            let mistakes = it.preferences().read(cx).mistakes();
            mistakes.get(of).cloned().unwrap_or_default()
        })
    }

    fn theme(cx: &TestAppContext) -> String {
        cx.read(|cx| cx.theme().theme_name().to_string())
    }
}

const PRESETS: &str = "[claude]\ndefault_preset = \"Plan\"\n\
    [[claude.presets]]\nname = \"Plan\"\nmodel = \"haiku\"\nmode = \"plan\"\n\
    [[claude.presets]]\nname = \"Edit\"\nmode = \"acceptEdits\"\n";

/// Nothing is written at first: a new thread starts with one of the default presets and the other is one
/// click away.
#[gpui_kit::test]
fn the_default_presets_are_there_until_the_user_writes_others(
    cx: &mut TestAppContext,
) {
    let test = open("settings-default-presets", 0, cx);
    assert_eq!(test.world.settings_file(), "");
    test.click("new-thread", cx);
    assert_eq!(test.count_label("Auto · Opus · Medium", cx), 1);
    test.click("preset-Plan", cx);
    assert_eq!(test.count_label("Plan · Fable · Extra high", cx), 1);
    let menus = |cx: &mut TestAppContext| {
        ["mode", "model", "effort"].map(|menu| test.count(menu, cx))
    };
    assert_eq!(menus(cx), [0; 3]);

    // Those of the user take the place of both, and none has to be the one of new threads.
    test.write_settings("[[claude.presets]]\nname = \"Mine\"\n", cx);
    assert_eq!(test.mistakes("settings.toml", cx), [] as [&str; 0]);
    assert_eq!(test.count("preset-Mine", cx), 1);
    assert_eq!(test.count("preset-Auto", cx), 0);
    test.run(OpenSettings, cx);
    test.click_label("Claude Code", cx);
    assert_eq!(test.count("reset", cx), 0, "there is nothing to go back to");
    test.write_settings("claude.default_preset = \"Plan\"\n", cx);
    test.click("reset", cx);
    test.wait_for_write(cx);
    assert_eq!(test.world.settings_file(), "", "it is Auto again");

    // And without any there are the menus.
    test.write_settings("claude.presets = []\n", cx);
    assert_eq!(test.mistakes("settings.toml", cx), [] as [&str; 0]);
    assert_eq!(menus(cx), [1; 3]);
    test.capture.expect_errors(&[]);
}

const PROFILES: &str = "[claude]\ndefault_preset = \"Plan\"\n\
    [[claude.profiles]]\nname = \"Ultra\"\nconfig_dir = \"~/.claude\"\n\
    [[claude.profiles]]\nname = \"Work\"\nconfig_dir = \"~/.claude-work\"\n\
    default_preset = \"Auto\"\npresets = [\"Auto\"]\n";

/// With one profile the plus makes a thread at once, with more it asks under which one.
#[gpui_kit::test]
fn a_thread_is_made_under_the_profile_of_the_menu(cx: &mut TestAppContext) {
    let test = open("settings-profiles", 0, cx);
    let shown = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let thread = state.find_thread(state.shown_thread()?, cx)?;
            Some((thread.id.clone(), thread.profile.to_string()))
        })
    };
    let presets = |cx: &mut TestAppContext| {
        ["preset-Auto", "preset-Plan"].map(|it| test.count(it, cx))
    };
    test.click("new-thread", cx);
    let (first, profile) = shown(cx).unwrap();
    assert_eq!((profile.as_str(), presets(cx)), ("main", [1, 1]));
    test.write("not sent", cx);

    // The new ones are offered at once, and the thread in sight goes on.
    test.write_settings(PROFILES, cx);
    assert_eq!(test.mistakes("settings.toml", cx), [] as [&str; 0]);
    assert_eq!(shown(cx).unwrap(), (first.clone(), "Ultra".into()));
    // One workspace out of sight cannot be read, and nobody has asked for it.
    assert_eq!(test.count_label("Not complete: threads", cx), 0);
    test.click("new-thread", cx);
    assert_eq!(shown(cx).unwrap().0, first, "the menu is open");
    test.click_label("Work", cx);
    let (second, profile) = shown(cx).unwrap();
    assert_ne!(second, first);
    assert_eq!((profile.as_str(), presets(cx)), ("Work", [1, 0]));
    assert_eq!(test.count_label("Auto · Opus · Medium", cx), 1);
    test.write("not sent", cx);

    // The key and the palette take the first one.
    test.press("cmd-n", cx);
    let (third, profile) = shown(cx).unwrap();
    assert_ne!(third, second);
    assert_eq!((profile.as_str(), presets(cx)), ("Ultra", [1, 1]));
    assert_eq!(test.count_label("Plan · Fable · Extra high", cx), 1);
    test.click("new-thread", cx);
    test.click_label("Ultra", cx);
    assert_eq!(shown(cx).unwrap().1, "Ultra");

    // The page shows them.
    test.run(OpenSettings, cx);
    test.click_label("Claude Code", cx);
    assert_eq!(test.count("profiles", cx), 1);
    assert_eq!(test.count("open-profiles", cx), 1);

    // A mistake in one leaves the other, which is then the only one.
    let wrong = PROFILES.replace("\"Auto\"]", "\"Nobody\"]");
    test.write_settings(&wrong, cx);
    let mistakes = test.mistakes("settings.toml", cx);
    assert!(
        mistakes[0].starts_with("line 10: claude.profiles:"),
        "{mistakes:?}"
    );
    test.click("new-thread", cx);
    assert_eq!(shown(cx).unwrap().1, "Ultra");
    test.capture.expect_errors(&[]);
}

/// The file of somebody who has used the names with `-`.
#[gpui_kit::test]
fn a_change_in_the_window_leaves_an_old_file_as_it_is_but_for_the_key(
    cx: &mut TestAppContext,
) {
    let test = open("settings-old", 0, cx);
    let old = PRESETS.replace("default_preset", "default-preset");
    test.write_settings(&old, cx);
    assert_eq!(test.mistakes("settings.toml", cx), [] as [&str; 0]);
    test.click("new-thread", cx);
    assert_eq!(test.count_label("Plan · Haiku", cx), 1);
    test.act(cx, |state, cx| {
        state.preferences().clone().update(cx, |it, cx| {
            it.set("claude.default_preset", Some(json!("Edit")), cx);
        });
    });
    test.wait_for_write(cx);
    let written = test.world.settings_file();
    assert_eq!(written, PRESETS.replacen("Plan", "Edit", 1));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_new_thread_has_the_default_preset_of_now(cx: &mut TestAppContext) {
    let test = open("settings-presets", 0, cx);
    let options = |cx: &TestAppContext| {
        test.read_with(cx, |state, cx| {
            let chat = state.conversation(cx).unwrap().chat.as_ref().unwrap();
            (chat.options.mode, chat.options.model.clone())
        })
    };
    test.click("new-thread", cx);
    let before = options(cx);
    let older = test.read(cx, |it| it.shown_thread().cloned()).unwrap();
    test.write_settings(PRESETS, cx);
    assert_eq!(options(cx), before, "one that is there stays as it was");
    let planned = (Mode::Plan, Some("haiku".to_string()));
    test.click("new-thread", cx);
    assert_eq!(options(cx), planned);
    // The command that begins another conversation makes a new thread too.
    test.click("preset-Edit", cx);
    test.click_label("Message", cx);
    test.write("/clear", cx);
    test.press("enter", cx);
    assert_eq!(options(cx), planned);
    // And so does the first one in a worktree.
    test.act(cx, |state, cx| {
        state
            .add_worktree("second-try".into(), None, None, cx)
            .detach();
    });
    test.click("new-thread", cx);
    assert_eq!(options(cx), planned);
    test.click(test.workspace_tab("aigent", cx), cx);
    test.act(cx, |state, cx| state.open_thread(older, cx));
    assert_eq!(options(cx), before);

    // The page shows them, and the one of new threads is chosen from them.
    test.run(OpenSettings, cx);
    test.click_label("Claude Code", cx);
    assert_eq!(test.count("presets", cx), 1);
    assert_eq!(test.count("open-presets", cx), 1);
    let set = |name: &str, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            state.preferences().clone().update(cx, |it, cx| {
                it.set("claude.default_preset", Some(json!(name)), cx);
            });
        });
        test.wait_for_write(cx);
    };
    set("Nobody", cx);
    assert_eq!(test.world.settings_file(), PRESETS);
    set("Edit", cx);
    let written = test.world.settings_file();
    assert_eq!(written, PRESETS.replacen("Plan", "Edit", 1));
    test.click("new-thread", cx);
    assert_eq!(options(cx).0, Mode::AcceptEdits);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_change_of_the_file_is_seen_in_the_open_window(cx: &mut TestAppContext) {
    let (test, _) = open_files("settings-file", &[("a.rs", TEXT)], cx);
    let height = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| editor.read(cx).line_height().unwrap())
    };
    let tab_width = |cx: &mut TestAppContext| {
        let editor = test.editor(cx);
        cx.read(|cx| editor.read(cx).indent_tab_size().tab_size)
    };
    let before = height(cx);
    assert_eq!(tab_width(cx), 4);
    test.write_settings(
        "[window]\ntheme = \"light\"\nfont_size = 18\n\
         [editor]\nfont_size = 26\ntab_width = 8\nwrap = true\n",
        cx,
    );
    test.expect_rest(cx);
    assert_eq!(Test::theme(cx), "Default Light");
    cx.read(|cx| {
        assert_eq!(cx.theme().font_size, px(18.));
        assert_eq!(cx.theme().mono_font_size, px(26.));
    });
    assert!(
        (height(cx) / before - 2.).abs() < 0.1,
        "{}",
        height(cx) / before
    );
    assert_eq!(tab_width(cx), 8);

    let told = Rc::new(RefCell::new(Vec::new()));
    let taken = told.clone();
    let _listens = cx.update(|cx| {
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            taken.borrow_mut().push(notice.title.clone());
        })
    });
    // A line of it is wrong: the file is told and the last value of that line stays.
    test.write_settings(
        "[window]\nfont_size = \"big\"\n[editor]\ntab_width = 2\n",
        cx,
    );
    assert_eq!(tab_width(cx), 2);
    let mistakes = test.mistakes("settings.toml", cx);
    assert_eq!(mistakes.len(), 1, "{mistakes:?}");
    assert!(mistakes[0].starts_with("line 2: "), "{mistakes:?}");
    assert_eq!(*told.borrow(), ["There is a mistake in settings.toml"]);

    // It is no TOML: all stays as it was, and a change in the window does not write over it.
    let broken = "[editor\ntab_width = 3\n";
    test.write_settings(broken, cx);
    assert_eq!(tab_width(cx), 2);
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.tab_width", Some(json!(6)), cx));
    });
    test.wait_for_write(cx);
    assert_eq!(test.world.settings_file(), broken);
    assert_eq!(tab_width(cx), 2);
    test.write_settings("", cx);
    assert_eq!(
        test.mistakes("settings.toml", cx),
        [] as [std::string::String; 0]
    );
    assert_eq!(Test::theme(cx), "One Dark");
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_window_writes_only_what_is_changed(cx: &mut TestAppContext) {
    let test = open("settings-window", 0, cx);
    test.write_settings("# mine\n[editor]\ntab_width = 8 # wide\nfuture = 1\n", cx);
    test.press("cmd-,", cx);
    assert_eq!(test.read(cx, |it| it.view.clone()), View::Settings);
    assert_eq!(test.count_label("Theme: Dark", cx), 1);
    test.click_label("Keys", cx);
    test.click_label("Editor", cx);
    test.click_label("Wrap long lines", cx);
    assert!(test.look(cx, |it, cx| it.settings(cx).editor.wrap));
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.tab_width", Some(json!(2)), cx));
    });
    // It holds at once and is written a while later.
    assert!(test.look(cx, |it, cx| it.settings(cx).editor.wrap));
    assert!(!test.world.settings_file().contains("wrap"));
    test.wait_for_write(cx);
    let content = test.world.settings_file();
    assert!(content.contains("# mine\n[editor]\n"), "{content}");
    assert!(
        content.contains("tab_width = 2 # wide\nfuture = 1\n"),
        "{content}"
    );
    assert!(content.contains("wrap = true"), "{content}");
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.wrap", Some(json!(false)), cx));
    });
    test.wait_for_write(cx);
    assert!(!test.world.settings_file().contains("wrap"));

    // A value that is not allowed changes nothing.
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.tab_width", Some(json!(0)), cx));
    });
    assert_eq!(test.look(cx, |it, cx| it.settings(cx).editor.tab_width), 2);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_key_is_changed_and_taken_away(cx: &mut TestAppContext) {
    let test = open("settings-keys", 0, cx);
    let is_collapsed =
        |cx: &TestAppContext| test.read(cx, |it| it.is_sidebar_collapsed);
    test.write_keys(
        "[[keys]]\nkey = \"cmd-b\"\naction = \"-aigent::ToggleSidebar\"\n\
         [[keys]]\nkey = \"ctrl-alt-b\"\naction = \"aigent::ToggleSidebar\"\n",
        cx,
    );
    test.press("cmd-b", cx);
    assert!(!is_collapsed(cx));
    test.press("ctrl-alt-b", cx);
    assert!(is_collapsed(cx));

    // The palette and the menu show the key that holds.
    let shown = |test: &Test, cx: &mut TestAppContext| {
        cx.update_window(test.window, |_, window, cx| {
            let keys = workbench::command_keys(window, cx);
            let row = keys.into_iter().find(|it| it.label == "Toggle Sidebar");
            row.unwrap().key.map(|key| format!("{key:?}"))
        })
        .unwrap()
        .unwrap()
    };
    assert!(
        shown(&test, cx).contains("alt: true"),
        "{}",
        shown(&test, cx)
    );

    // One that is wrong is told, the others hold.
    test.write_keys(
        "[[keys]]\nkey = \"cmd-e\"\naction = \"aigent::Fly\"\n\
         [[keys]]\nkey = \"cmd-e\"\naction = \"aigent::ToggleSidebar\"\n",
        cx,
    );
    assert_eq!(
        test.mistakes("keymap.toml", cx),
        ["line 1: there is no action aigent::Fly"]
    );
    test.press("cmd-e", cx);
    assert!(!is_collapsed(cx));
    test.press("cmd-b", cx);
    assert!(is_collapsed(cx), "the default one is back");
    test.write_keys("[[keys", cx);
    test.press("cmd-e", cx);
    assert!(!is_collapsed(cx), "a broken file keeps the keys");
    assert_eq!(test.mistakes("keymap.toml", cx).len(), 1);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_theme_is_seen_in_the_palette_before_it_is_chosen(cx: &mut TestAppContext) {
    // Nothing runs in this workspace, so the window can rest.
    let test = open("settings-themes", 4, cx);
    test.run(OpenThemes, cx);
    assert_eq!(Test::theme(cx), "One Dark");
    test.write("light", cx);
    assert_eq!(Test::theme(cx), "Default Light");
    test.press("escape", cx);
    test.press("escape", cx);
    assert_eq!(test.count("palette", cx), 0);
    assert_eq!(Test::theme(cx), "One Dark");

    test.run(OpenThemes, cx);
    test.write("light", cx);
    test.press("enter", cx);
    assert_eq!(Test::theme(cx), "Default Light");
    test.wait_for_write(cx);
    let content = test.world.settings_file();
    assert!(content.contains("theme = \"light\""), "{content}");
    assert!(
        !content.contains("light_theme"),
        "it is the default one: {content}"
    );

    test.write_settings("[window]\ndark_theme = \"Gone\"\n", cx);
    assert_eq!(
        test.mistakes("the themes", cx),
        ["there is no dark theme \"Gone\""]
    );
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn quit_asks_about_unsaved_text(cx: &mut TestAppContext) {
    let (test, cwd) = open_files("settings-quit", &[("a.rs", TEXT)], cx);
    test.go_to(1, 1, cx);
    test.write("x", cx);
    test.press("cmd-q", cx);
    assert_eq!(test.count("cancel-close", cx), 1);
    assert_eq!(cx.windows().len(), 1);
    test.click("cancel-close", cx);
    assert_eq!(cx.windows().len(), 1);
    test.press("cmd-q", cx);
    cx.update_window(test.window, |_, window, cx| {
        window.click("save-files", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let saved = test.world.file_on_disk(&cwd, "a.rs");
    assert_eq!(saved.as_deref(), Some(format!("x{TEXT}").as_str()));
    assert_eq!(cx.windows(), [] as [gpui_kit::AnyWindowHandle; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_text_is_saved_by_itself_after_a_pause(cx: &mut TestAppContext) {
    let (test, cwd) = open_files("settings-autosave", &[("a.rs", TEXT)], cx);
    let on_disk = || test.world.file_on_disk(&cwd, "a.rs").unwrap();
    test.go_to(1, 1, cx);
    test.write("x", cx);
    cx.executor().advance_clock(Duration::from_secs(60));
    test.draw(cx);
    assert_eq!(on_disk(), TEXT, "it is off by default");

    // Also a file that is open and has a change already.
    test.write_settings("[editor]\nautosave_delay = 2000\n", cx);
    cx.executor().advance_clock(Duration::from_millis(1500));
    test.write("y", cx);
    cx.executor().advance_clock(Duration::from_millis(1500));
    test.draw(cx);
    assert_eq!(on_disk(), TEXT, "the user still writes");
    cx.executor().advance_clock(Duration::from_millis(600));
    test.draw(cx);
    assert_eq!(on_disk(), format!("xy{TEXT}"));

    // Another program has changed the file: the user has to say which one stays.
    test.world.write_file(&cwd, "a.rs", Some("other"));
    test.write("z", cx);
    cx.executor().advance_clock(Duration::from_secs(10));
    test.draw(cx);
    assert_eq!(on_disk(), "other");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn commands_of_the_window_do_what_they_say(cx: &mut TestAppContext) {
    let (test, cwd) =
        open_files("settings-commands", &[("a.rs", TEXT), ("b.rs", TEXT)], cx);
    test.act(cx, |it, cx| it.open_file("b.rs".into(), cx));
    let tab = |cx: &TestAppContext| test.read(cx, |it| it.tab);
    assert_eq!(tab(cx), Some(1));
    test.run(NextTab, cx);
    assert_eq!(tab(cx), None, "the page is the first");
    test.run(PreviousTab, cx);
    assert_eq!(tab(cx), Some(1));
    test.run(CopyPath, cx);
    let copied = cx
        .read_from_clipboard()
        .as_ref()
        .and_then(ClipboardItem::text);
    assert_eq!(copied, Some(cwd.join("b.rs").display().to_string()));

    test.run(ZoomIn, cx);
    assert_eq!(cx.read(|cx| cx.theme().font_size), px(16. * 1.1));
    test.run(ZoomReset, cx);
    assert_eq!(cx.read(|cx| cx.theme().font_size), px(16.));

    test.run(OpenSettings, cx);
    assert_eq!(tab(cx), None);
    let menus = cx.update(|cx| cx.get_menus()).unwrap();
    let names: Vec<_> = menus.iter().map(|it| it.name.to_string()).collect();
    assert_eq!(
        names,
        ["Aigent", "File", "Edit", "View", "Go", "Terminal", "Window"]
    );
    let last = menus[0].items.last();
    let is_quit = matches!(last, Some(OwnedMenuItem::Action { action, .. })
        if action.partial_eq(&Quit));
    assert!(is_quit);
    test.capture.expect_errors(&[]);
}

impl Test {
    /// Opens the page of the plugins as the user does.
    fn open_plugins(&self, cx: &mut TestAppContext) {
        self.press("cmd-,", cx);
        self.click_label("Plugins", cx);
    }

    fn plugin(&self, name: &str, cx: &TestAppContext) -> PluginState {
        self.look(cx, |it, cx| {
            let list = it.plugins().unwrap().read(cx).list().unwrap();
            let mut all = list.plugins.iter();
            all.find(|it| it.id.name == name).unwrap().state.clone()
        })
    }

    /// The buttons of the plugin that are drawn.
    fn buttons(&self, name: &str, cx: &mut TestAppContext) -> Vec<&'static str> {
        let all = [
            "install", "update", "restart", "turn-off", "turn-on", "remove",
        ];
        let is_drawn = |it: &&str| {
            let id = SharedString::from(format!("{it}-aigent.{name}"));
            self.count(id, cx) == 1
        };
        all.into_iter().filter(is_drawn).collect()
    }

    fn click_plugin(&self, button: &str, name: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(format!("{button}-aigent.{name}"));
        self.click(id, cx);
    }
}

#[gpui_kit::test]
fn each_plugin_has_its_state_and_what_can_be_done(cx: &mut TestAppContext) {
    let test = open("settings-plugins", 4, cx);
    test.open_plugins(cx);
    for (name, buttons) in [
        ("css", &[][..]),
        ("json", &["install"]),
        ("php", &["turn-on", "remove"]),
        ("rust", &["update", "restart", "turn-off", "remove"]),
        ("sql", &["restart", "turn-off", "remove"]),
        ("typescript", &["turn-off", "remove"]),
    ] {
        assert_eq!(test.buttons(name, cx), buttons, "{name}");
    }
    test.expect_rest(cx);

    test.click_plugin("turn-off", "typescript", cx);
    assert_eq!(test.plugin("typescript", cx), PluginState::Off);
    assert_eq!(test.buttons("typescript", cx), ["turn-on", "remove"]);
    test.click_plugin("turn-on", "typescript", cx);
    assert_eq!(test.plugin("typescript", cx), PluginState::Sleeping);
    test.click_plugin("restart", "sql", cx);
    assert_eq!(test.plugin("sql", cx), PluginState::Running);
    test.click_plugin("update", "rust", cx);
    assert_eq!(
        test.buttons("rust", cx),
        ["restart", "turn-off", "remove"],
        "there is no other update"
    );
    test.click_plugin("install", "json", cx);
    assert_eq!(test.plugin("json", cx), PluginState::Sleeping);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_plugin_is_removed_after_a_question(cx: &mut TestAppContext) {
    let test = open("settings-plugin-removed", 4, cx);
    test.open_plugins(cx);
    let remove = |button: &'static str, cx: &mut TestAppContext| {
        test.click_plugin("remove", "php", cx);
        assert_eq!(test.plugin("php", cx), PluginState::Off, "it asks first");
        assert_eq!(test.count_label("Remove the plugin?", cx), 1);
        test.press(button, cx);
        assert_eq!(test.count_label("Remove the plugin?", cx), 0);
    };
    remove("escape", cx);
    assert_eq!(test.plugin("php", cx), PluginState::Off);
    remove("enter", cx);
    assert_eq!(test.plugin("php", cx), PluginState::NotInstalled);
    assert_eq!(test.buttons("php", cx), ["install"]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_page_of_plugins_says_why_nothing_can_be_installed(cx: &mut TestAppContext) {
    let test = open("settings-no-plugins", 4, cx);
    test.world.plugins().set_source(ListSource::NoFolder);
    // Nobody tells of it, the page asks when it comes in sight.
    test.open_plugins(cx);
    let source = |cx: &TestAppContext| {
        test.look(cx, |it, cx| {
            let list = it.plugins().unwrap().read(cx).list().unwrap();
            list.source.clone()
        })
    };
    assert_eq!(source(cx), ListSource::NoFolder);
    assert_eq!(test.count("plugins-notice", cx), 1);

    // Another folder is asked for its list once it is in the file.
    test.world.plugins().set_source(ListSource::Read);
    test.write_settings("[plugins]\nfolder = \"/plugins\"\n", cx);
    assert_eq!(source(cx), ListSource::Read);
    assert_eq!(test.count("plugins-notice", cx), 0);
    let why = ListSource::Unreadable("index.toml cannot be read".into());
    test.world.plugins().set_source(why.clone());
    test.write_settings("[plugins]\nfolder = \"/other\"\n", cx);
    assert_eq!(source(cx), why);
    assert_eq!(test.count("plugins-notice", cx), 1);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}
