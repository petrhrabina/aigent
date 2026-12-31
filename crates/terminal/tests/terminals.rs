//! The open terminals over shells that run nothing.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{AppContext, Entity, TestAppContext};
use libghostty_vt::key;
use serde_json::json;
use terminal::{
    Command, Error, Event, FakeShell, Id, KeyInput, Opened, Options, Phase, Place,
    Shells, Size, Start, Terminal, Terminals,
};
use workspace::WorkspaceId;

const SIZE: Size = Size {
    columns: 80,
    lines: 24,
    cell_width: 8,
    cell_height: 17,
};

/// Opens a shell in each folder but `/gone`.
#[derive(Default)]
struct Fakes(Mutex<Vec<FakeShell>>);

impl Shells for Fakes {
    fn open(&self, start: &Start) -> Result<Opened, Error> {
        if start.cwd == *"/gone" {
            return Err(Error::NoFolder(start.cwd.clone()));
        }
        let (shell, opened) = FakeShell::open(start, "main".into(), String::new());
        self.0.lock().unwrap().push(shell);
        Ok(opened)
    }
}

struct Test {
    shells: Arc<Fakes>,
    terminals: Entity<Terminals>,
    /// What the terminals have said.
    told: Rc<RefCell<Vec<String>>>,
}

fn start(cx: &mut TestAppContext) -> Test {
    let shells = Arc::new(Fakes::default());
    let terminals = cx.new(|_| Terminals::new(shells.clone(), BTreeMap::default()));
    let told = Rc::new(RefCell::new(Vec::new()));
    let telling = told.clone();
    cx.update(|cx| {
        cx.subscribe(&terminals, move |_, event, _| {
            telling.borrow_mut().push(match event {
                Event::NotOpened(error) => error.to_string(),
                Event::Emptied(workspace) => format!("{workspace} is empty"),
                Event::Moved => "moved".to_string(),
                Event::PathClicked { .. } => "a path was clicked".to_string(),
                Event::CommandEnded {
                    terminal,
                    code,
                    took,
                } => format!("{terminal} ended {code:?} after {took:?}"),
                Event::NotificationAsked {
                    terminal,
                    title,
                    body,
                } => format!("{terminal} asks {title}|{body}"),
            });
        })
        .detach();
    });
    Test {
        shells,
        terminals,
        told,
    }
}

impl Test {
    /// Opens a shell of the workspace, which has a folder of the same name.
    fn open(&self, workspace: &str, cx: &mut TestAppContext) -> Id {
        self.start(workspace, None, cx)
    }

    fn start(
        &self,
        workspace: &str,
        task: Option<&str>,
        cx: &mut TestAppContext,
    ) -> Id {
        let cwd = PathBuf::from(format!("/{workspace}"));
        let place = Place {
            workspace: WorkspaceId::new(workspace),
            folder: cwd.clone(),
            cwd,
        };
        let id = self.terminals.update(cx, |it, cx| {
            let id = it.open(place, task.map(Into::into), cx);
            it.fit(id, SIZE, None, cx);
            id
        });
        cx.run_until_parked();
        id
    }

    fn read<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&Terminals, &gpui_kit::App) -> T,
    ) -> T {
        cx.read(|cx| read(self.terminals.read(cx), cx))
    }
}

#[gpui_kit::test]
fn each_workspace_has_its_terminals_and_the_one_of_the_user(
    cx: &mut TestAppContext,
) {
    let test = start(cx);
    let (shop, blog) = (WorkspaceId::new("shop"), WorkspaceId::new("blog"));
    let [first, second] = [test.open("shop", cx), test.open("shop", cx)];
    let other = test.open("blog", cx);
    let selected = |cx: &TestAppContext| {
        test.read(cx, |it, _| [it.selected(&shop), it.selected(&blog)])
    };
    assert_eq!(selected(cx), [Some(second), Some(other)]);

    test.terminals.update(cx, |it, cx| it.select(first, cx));
    assert_eq!(selected(cx), [Some(first), Some(other)]);
    test.terminals.update(cx, |it, cx| it.close(first, cx));
    assert_eq!(selected(cx), [Some(second), Some(other)]);
    cx.run_until_parked();
    assert!(test.shells.0.lock().unwrap()[0].is_closed());

    assert_eq!(*test.told.borrow(), [] as [String; 0]);
    test.terminals.update(cx, |it, cx| it.close(second, cx));
    assert_eq!(*test.told.borrow(), ["shop is empty"]);
    assert_eq!(selected(cx), [None, Some(other)]);
}

#[gpui_kit::test]
fn a_shell_that_the_user_ends_closes_and_one_that_did_not_start_stays(
    cx: &mut TestAppContext,
) {
    let test = start(cx);
    let id = test.open("shop", cx);
    let terminal = test.read(cx, |it, _| it.find(id).unwrap().terminal.clone());
    terminal.update(cx, |it, _| it.write("exit\r"));
    terminal.update(cx, Terminal::settle);
    cx.run_until_parked();
    assert!(test.read(cx, |it, _| it.find(id).is_none()));

    let id = test.open("gone", cx);
    let phase = test.read(cx, |it, cx| {
        it.find(id).unwrap().terminal.read(cx).phase().clone()
    });
    let reason = "The folder /gone does not exist";
    assert_eq!(phase, Phase::Failed(reason.into()));
    assert_eq!(*test.told.borrow(), ["shop is empty", reason]);
}

#[gpui_kit::test]
fn a_command_and_a_task_say_how_long_they_ran(cx: &mut TestAppContext) {
    let test = start(cx);
    let settle = |id: Id, cx: &mut TestAppContext| {
        let terminal = test.read(cx, |it, _| it.find(id).unwrap().terminal.clone());
        terminal.update(cx, Terminal::settle);
        cx.run_until_parked();
    };
    let shell = |index: usize| test.shells.0.lock().unwrap()[index].clone();
    let id = test.open("shop", cx);
    settle(id, cx);
    cx.executor().advance_clock(Duration::from_secs(5));
    shell(0).print("\x1b]133;C\x07");
    settle(id, cx);
    cx.executor().advance_clock(Duration::from_secs(3));
    shell(0).print("\x1b]133;D;2\x07\x1b]9;it is ready\x07");
    settle(id, cx);
    let told = ["1 ended Some(2) after 3s", "1 asks |it is ready"];
    assert_eq!(*test.told.borrow(), told);

    // The marks of a shell inside of a task are not those of the task.
    test.told.borrow_mut().clear();
    let id = test.start("shop", Some("run"), cx);
    settle(id, cx);
    cx.executor().advance_clock(Duration::from_secs(4));
    shell(1).print("\x1b]133;C\x07\x1b]133;D;0\x07");
    settle(id, cx);
    cx.executor().advance_clock(Duration::from_secs(4));
    shell(1).end(None);
    settle(id, cx);
    assert_eq!(*test.told.borrow(), ["2 ended None after 8s"]);
}

#[gpui_kit::test]
fn the_layout_has_the_shells_until_the_workspace_is_forgotten(
    cx: &mut TestAppContext,
) {
    let test = start(cx);
    let shop = WorkspaceId::new("shop");
    let id = test.open("shop", cx);
    test.terminals
        .update(cx, |it, cx| it.set_panels(&shop, json!("panels"), cx));
    assert_eq!(*test.told.borrow(), ["moved"]);
    let layouts = test.read(cx, Terminals::layouts);
    let layout = &layouts["shop"];
    assert_eq!(layout.panels, json!("panels"));
    assert_eq!(layout.folders[&id.to_string()], PathBuf::from("/shop"));
    // They are open, so there is nothing to bring back.
    assert!(test.read(cx, |it, _| it.saved(&shop).is_none()));

    // As after another start.
    let next = cx.new(|_| Terminals::new(test.shells.clone(), layouts.clone()));
    assert_eq!(
        cx.read(|cx| next.read(cx).saved(&shop).cloned()).as_ref(),
        Some(layout)
    );
    next.update(cx, |it, _| it.forget(&shop));
    assert!(cx.read(|cx| next.read(cx).layouts(cx)).is_empty());
}

#[gpui_kit::test]
fn a_terminal_knows_its_options_and_whether_the_user_has_written(
    cx: &mut TestAppContext,
) {
    let test = start(cx);
    let id = test.open("shop", cx);
    let terminal = test.read(cx, |it, _| it.find(id).unwrap().terminal.clone());
    let options = Options {
        scrollback_lines: 7,
        ..Options::default()
    };
    terminal.update(cx, |it, _| it.configure(options.clone()));
    assert_eq!(
        cx.read(|cx| (**terminal.read(cx).options()).clone()),
        options
    );

    // A key that was held when the terminal was opened is only let go in it.
    let has_input = |action, cx: &mut TestAppContext| {
        let input = KeyInput {
            action,
            key: key::Key::A,
            modifiers: key::Mods::empty(),
            consumed: key::Mods::empty(),
            text: Some("a".into()),
            unshifted: 'a',
        };
        terminal.update(cx, |it, _| {
            it.tell(Command::Key(input));
            it.has_input()
        })
    };
    assert!(!has_input(key::Action::Release, cx));
    assert!(has_input(key::Action::Press, cx));
}

#[gpui_kit::test]
fn the_end_of_a_terminal_that_was_closed_is_no_news(cx: &mut TestAppContext) {
    let test = start(cx);
    let id = test.open("shop", cx);
    let terminal = test.read(cx, |it, _| it.find(id).unwrap().terminal.clone());
    terminal.update(cx, |it, cx| {
        it.settle(cx);
        drop(it.close(cx));
        it.take_news(cx);
        assert_eq!(*it.phase(), Phase::Running);
    });
}
