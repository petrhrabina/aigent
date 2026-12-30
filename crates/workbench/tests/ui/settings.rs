//! The settings, the keys and the themes in the window, over the files that the mock keeps in memory.

use std::cell::RefCell;

use app_state::Notice;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{ClipboardItem, OwnedMenuItem};
use serde_json::json;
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

    fn write_settings(&self, text: &str, cx: &mut TestAppContext) {
        self.backend.write_settings(text);
        self.draw(cx);
    }

    fn write_keys(&self, text: &str, cx: &mut TestAppContext) {
        self.backend.write_keys(text);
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
        "[window]\ntheme = \"light\"\nfont-size = 18\n\
         [editor]\nfont-size = 26\ntab-width = 8\nwrap = true\n",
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
        "[window]\nfont-size = \"big\"\n[editor]\ntab-width = 2\n",
        cx,
    );
    assert_eq!(tab_width(cx), 2);
    let mistakes = test.mistakes("settings.toml", cx);
    assert_eq!(mistakes.len(), 1, "{mistakes:?}");
    assert!(mistakes[0].starts_with("line 2: "), "{mistakes:?}");
    assert_eq!(*told.borrow(), ["There is a mistake in settings.toml"]);

    // It is no TOML: all stays as it was, and a change in the window does not write over it.
    let broken = "[editor\ntab-width = 3\n";
    test.write_settings(broken, cx);
    assert_eq!(tab_width(cx), 2);
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.tab-width", Some(json!(6)), cx));
    });
    test.wait_for_write(cx);
    assert_eq!(test.backend.settings_file(), broken);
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
    test.write_settings("# mine\n[editor]\ntab-width = 8 # wide\nfuture = 1\n", cx);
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
            .update(cx, |it, cx| it.set("editor.tab-width", Some(json!(2)), cx));
    });
    // It holds at once and is written a while later.
    assert!(test.look(cx, |it, cx| it.settings(cx).editor.wrap));
    assert!(!test.backend.settings_file().contains("wrap"));
    test.wait_for_write(cx);
    let content = test.backend.settings_file();
    assert!(content.contains("# mine\n[editor]\n"), "{content}");
    assert!(
        content.contains("tab-width = 2 # wide\nfuture = 1\n"),
        "{content}"
    );
    assert!(content.contains("wrap = true"), "{content}");
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.wrap", Some(json!(false)), cx));
    });
    test.wait_for_write(cx);
    assert!(!test.backend.settings_file().contains("wrap"));

    // A value that is not allowed changes nothing.
    test.act(cx, |it, cx| {
        it.preferences()
            .clone()
            .update(cx, |it, cx| it.set("editor.tab-width", Some(json!(0)), cx));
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
    let content = test.backend.settings_file();
    assert!(content.contains("theme = \"light\""), "{content}");
    assert!(
        !content.contains("light-theme"),
        "it is the default one: {content}"
    );

    test.write_settings("[window]\ndark-theme = \"Gone\"\n", cx);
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
    let saved = test.backend.file_on_disk(&cwd, "a.rs");
    assert_eq!(saved.as_deref(), Some(format!("x{TEXT}").as_str()));
    assert_eq!(cx.windows(), [] as [gpui_kit::AnyWindowHandle; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_text_is_saved_by_itself_after_a_pause(cx: &mut TestAppContext) {
    let (test, cwd) = open_files("settings-autosave", &[("a.rs", TEXT)], cx);
    let on_disk = || test.backend.file_on_disk(&cwd, "a.rs").unwrap();
    test.go_to(1, 1, cx);
    test.write("x", cx);
    cx.executor().advance_clock(Duration::from_secs(60));
    test.draw(cx);
    assert_eq!(on_disk(), TEXT, "it is off by default");

    // Also a file that is open and has a change already.
    test.write_settings("[editor]\nautosave-delay = 2000\n", cx);
    cx.executor().advance_clock(Duration::from_millis(1500));
    test.write("y", cx);
    cx.executor().advance_clock(Duration::from_millis(1500));
    test.draw(cx);
    assert_eq!(on_disk(), TEXT, "the user still writes");
    cx.executor().advance_clock(Duration::from_millis(600));
    test.draw(cx);
    assert_eq!(on_disk(), format!("xy{TEXT}"));

    // Another program has changed the file: the user has to say which one stays.
    test.backend.write_file(&cwd, "a.rs", Some("other"));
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
