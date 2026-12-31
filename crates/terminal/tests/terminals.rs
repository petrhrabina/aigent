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

use gpui_kit::{AppContext, Entity, TestAppContext};
use serde_json::json;
use terminal::{
    Error, Event, FakeShell, Id, Opened, Phase, Place, Shells, Size, Start,
    Terminal, Terminals,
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
        let cwd = PathBuf::from(format!("/{workspace}"));
        let place = Place {
            workspace: WorkspaceId::new(workspace),
            folder: cwd.clone(),
            cwd,
        };
        let id = self.terminals.update(cx, |it, cx| {
            let id = it.open(place, None, cx);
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
