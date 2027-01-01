//! The tree of pages with the projects in it: what is in it, where its rows lead and what can be done with a
//! project.

use diagnostics::capture_all_threads;
use project::{Project, Store as _};
use window::LocalParts;
use workspace::Store as _;

use super::pages::folders;
use super::real::{Disk, open_again, open_real, open_store};
use super::*;

/// Names of projects of the workspace aigent in the mock.
const ACP: &str = "Remove ACP";
const MERMAID: &str = "Mermaid diagrams in the chat";
const ARCHIVED: &str = "macOS only";

impl<B: 'static> Test<B> {
    fn open_pages(&self, cx: &mut TestAppContext) {
        self.act(cx, |state, cx| state.open_panel(Panel::Pages, cx));
    }

    /// The rows from the title of the section down.
    fn section(&self, cx: &mut TestAppContext) -> Vec<String> {
        let rows = self.tree(cx).into_iter();
        rows.skip_while(|it| it != "Projects").collect()
    }

    fn known_project(&self, name: &str, cx: &TestAppContext) -> Project {
        self.read_with(cx, |state, cx| {
            let mut projects = state.projects(cx).items().iter();
            projects.find(|it| it.name == name).unwrap().clone()
        })
    }

    /// The rows that are marked.
    fn marked(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update_window(self.window, |_, window, _| {
            let rows = window.find_all_by_role(gpui_kit::Role::TreeItem);
            let marked = rows.iter().filter(|it| it.selected() == Some(true));
            marked.map(|it| it.label().unwrap().to_string()).collect()
        })
        .unwrap()
    }

    /// Of which project the page in the center is, and its id.
    fn page_in_sight(&self, cx: &TestAppContext) -> Option<(Scope, String)> {
        self.read(cx, |state| {
            let (scope, id) = state.page_in_sight()?;
            Some((scope.clone(), id.to_string()))
        })
    }

    fn search_pages(&self, text: &str, cx: &mut TestAppContext) {
        let field = cx.update_window(self.window, |_, window, _| {
            window.find_by_label("Search pages").bounds().center()
        });
        let mut inner = VisualTestContext::from_window(self.window, cx);
        inner.simulate_click(field.unwrap(), Modifiers::default());
        self.press("cmd-a", cx);
        self.write(text, cx);
        self.wait_for_search(cx);
    }
}

#[gpui_kit::test]
fn a_project_is_a_folder_with_its_pages(cx: &mut TestAppContext) {
    let test = open("tree-projects", 0, cx);
    test.open_pages(cx);
    let all = ["Projects", ACP, MERMAID, "Rewrite to GPUI"];
    assert_eq!(test.section(cx), all);

    // Two have a page with the same name, each opens its own.
    test.click_label(ACP, cx);
    assert_eq!(
        test.section(cx),
        [all[0], ACP, "Task", "Findings", MERMAID, all[3]]
    );
    test.click_label("Findings", cx);
    let scope = |name: &str, cx: &TestAppContext| {
        Scope::Project(test.known_project(name, cx).id)
    };
    assert_eq!(test.page_in_sight(cx).unwrap().0, scope(ACP, cx));
    assert_eq!(test.read_with(cx, WindowState::title), "Findings");
    test.click_label(ACP, cx);
    assert_eq!(test.section(cx), all);
    test.click_label(MERMAID, cx);
    test.click_label("Task", cx);
    assert_eq!(test.page_in_sight(cx).unwrap().0, scope(MERMAID, cx));
    test.read_with(cx, |state, cx| {
        let page = page::markdown(state.page(cx).unwrap().ready().unwrap());
        assert!(page.contains("Draw the diagrams"), "{page}");
    });
    stop_threads(&test.world);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

/// Something else in the center has no row, and none is marked then.
#[gpui_kit::test]
fn the_page_in_the_center_is_marked_only_while_it_is_there(cx: &mut TestAppContext) {
    let test = open("tree-open", 0, cx);
    test.open_pages(cx);
    test.click_label(MERMAID, cx);
    test.click_label("Task", cx);
    assert_eq!(test.marked(cx), ["Task"]);
    test.act(cx, |state, cx| state.open_file("README.md".into(), cx));
    assert_eq!(test.marked(cx), [""; 0]);
    test.act(cx, WindowState::select_page_tab);
    assert_eq!(test.marked(cx), ["Task"]);
    // A click on a folder leads nowhere.
    test.click_label(ACP, cx);
    assert_eq!(test.marked(cx), ["Task"]);
    test.act(cx, WindowState::open_problems);
    assert_eq!(test.marked(cx), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_archive_takes_the_place_of_the_projects(cx: &mut TestAppContext) {
    let test = open("tree-archive", 0, cx);
    test.open_pages(cx);
    test.click("archived-projects", cx);
    assert_eq!(test.section(cx), ["Projects", ARCHIVED]);
    // Its pages can be read there.
    test.click_label(ARCHIVED, cx);
    test.click_label("Summary", cx);
    assert_eq!(test.read_with(cx, WindowState::title), "Summary");
    test.read_with(cx, |state, cx| {
        assert!(state.page(cx).unwrap().ready().is_some());
    });

    // The way back asks nothing.
    test.right_click_label(ARCHIVED, cx);
    test.click_label("Take back from the archive", cx);
    assert!(!test.known_project(ARCHIVED, cx).archived);
    assert_eq!(test.section(cx), ["Projects", "No archived projects"]);
    test.click("archived-projects", cx);
    assert!(test.section(cx).contains(&ARCHIVED.to_string()));

    test.right_click_label(ACP, cx);
    test.click_label("Archive…", cx);
    assert!(!test.known_project(ACP, cx).archived, "the user is asked");
    test.click("ok", cx);
    assert!(test.known_project(ACP, cx).archived);
    assert!(!test.section(cx).contains(&ACP.to_string()));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_project_is_renamed_and_described_in_one_form(cx: &mut TestAppContext) {
    let test = open("tree-edit", 0, cx);
    test.open_pages(cx);
    let id = test.known_project(MERMAID, cx).id;
    test.click_label(MERMAID, cx);
    test.right_click_label(MERMAID, cx);
    test.click_label("Rename and describe…", cx);
    test.press("cmd-a", cx);
    test.write("Diagrams", cx);
    test.press("tab", cx);
    test.press("cmd-a", cx);
    test.write("In the chat", cx);
    test.click("submit-form", cx);
    let project = test.known_project("Diagrams", cx);
    assert_eq!((&project.id, &*project.description), (&id, "In the chat"));
    // It stays unfolded.
    assert_eq!(
        test.section(cx),
        ["Projects", ACP, "Diagrams", "Task", "Rewrite to GPUI"]
    );
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_new_project_is_unfolded_and_its_page_opens(cx: &mut TestAppContext) {
    let test = open("tree-new", 0, cx);
    test.open_pages(cx);
    // From the archive, where a new one is not.
    test.click("archived-projects", cx);
    test.click("new-project", cx);
    test.write("Returns", cx);
    test.click("submit-form", cx);
    let page = "About the project";
    assert_eq!(test.section(cx)[4..], ["Returns", page]);
    let project = test.known_project("Returns", cx).id;
    assert_eq!(test.page_in_sight(cx).unwrap().0, Scope::Project(project));

    // Links in it go by the folders on the disk, where the pages of the workspace are one above.
    test.act(cx, |state, cx| state.open_link("../errors.mdx", cx));
    let (scope, id) = test.page_in_sight(cx).unwrap();
    assert!(matches!(scope, Scope::Workspace(_)), "{scope:?}");
    assert_eq!(id, "errors.mdx");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_search_finds_the_pages_of_projects(cx: &mut TestAppContext) {
    let test = open("tree-search", 0, cx);
    test.open_pages(cx);
    test.search_pages("task", cx);
    let (acp, mermaid) = (format!("Task – {ACP}"), format!("Task – {MERMAID}"));
    assert_eq!(test.tree(cx), [acp.clone(), mermaid.clone()]);
    test.click_label(&mermaid, cx);
    let scope = Scope::Project(test.known_project(MERMAID, cx).id);
    assert_eq!(test.page_in_sight(cx).unwrap().0, scope);
    // By the name of the project all its pages are found.
    test.search_pages("remove acp", cx);
    assert_eq!(test.tree(cx), [acp, format!("Findings – {ACP}")]);
    test.search_pages("decisions", cx);
    assert_eq!(test.tree(cx), ["Decisions"]);
    // The archived ones are found in the archive.
    test.search_pages("summary", cx);
    assert_eq!(test.tree(cx), [""; 0]);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_palette_unfolds_a_project(cx: &mut TestAppContext) {
    let test = open("tree-palette", 0, cx);
    test.act(cx, WindowState::open_problems);
    test.act(cx, WindowState::toggle_sidebar);
    test.run(OpenPalette, cx);
    test.write(&format!(":{ACP}"), cx);
    test.press("enter", cx);
    assert!(test.section(cx).contains(&"Findings".to_string()));

    // What leads to an archived one shows the archive.
    let archived = test.known_project(ARCHIVED, cx).id;
    test.act(cx, |state, cx| state.show_project(archived, cx));
    assert_eq!(test.section(cx), ["Projects", ARCHIVED, "Summary"]);
    let other = test.known_project(MERMAID, cx).id;
    test.act(cx, |state, cx| state.show_project(other, cx));
    assert!(test.section(cx).contains(&MERMAID.to_string()));
    assert_eq!(test.read(cx, |state| state.view.clone()), View::Problems);
    test.capture.expect_errors(&[]);
}

/// Without the folders for pages a project is only its name.
#[gpui_kit::test]
fn projects_are_there_also_without_pages(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let test = open_real("tree-without-pages", &[&cwd], cx);
    test.click("Pages", cx);
    assert_eq!(test.tree(cx), ["Projects", "No projects"]);
    test.click("new-project", cx);
    test.write("Returns", cx);
    test.click("submit-form", cx);
    assert_eq!(test.tree(cx), ["Projects", "Returns", "No pages"]);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn folders_of_projects_do_not_mix_with_others(cx: &mut TestAppContext) {
    let disk = Disk::new();
    let cwd = disk.folder("app", &["a.txt"]);
    let folders = folders();
    for path in ["guides/a.mdx", "projects/guides/b.mdx"] {
        let path = folders.pages.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "Text").unwrap();
    }
    let world = LocalParts::new(open_store()).with_pages(folders).unwrap();
    let main = world.workspaces().add(&cwd).unwrap().cwd;
    for name in ["guides", "Shop"] {
        world.projects().add(&main, name, "").unwrap();
    }
    let test = open_again(capture_all_threads("tree-folders"), world, cx);
    test.open_pages(cx);
    let project = test.known_project("Shop", cx).id;
    test.act(cx, |state, cx| state.show_project(project.clone(), cx));
    assert_eq!(
        test.tree(cx),
        ["guides", "Projects", "guides", "Shop", "guides"]
    );
    // The last one is the folder in the project.
    let rows = cx.update_window(test.window, |_, window, _| {
        let rows = window.find_all_by_role(gpui_kit::Role::TreeItem);
        rows.last().unwrap().bounds().center()
    });
    let mut inner = VisualTestContext::from_window(test.window, cx);
    inner.simulate_click(rows.unwrap(), Modifiers::default());
    test.draw(cx);
    assert_eq!(
        test.tree(cx),
        ["guides", "Projects", "guides", "Shop", "guides", "b"]
    );
    test.click_label("b", cx);
    let expected = (Scope::Project(project), "guides/b.mdx".to_string());
    assert_eq!(test.page_in_sight(cx), Some(expected));
    test.capture.expect_errors(&[]);
}

/// The menu is gone when the form closes, so the focus must not go back to it.
#[gpui_kit::test]
fn the_keys_hold_after_what_a_menu_has_opened(cx: &mut TestAppContext) {
    let test = open("tree-keys", 0, cx);
    test.open_pages(cx);
    for (item, way) in [
        ("Rename and describe…", "cancel-form"),
        ("Rename and describe…", "submit-form"),
        ("Archive…", "cancel"),
    ] {
        test.right_click_label(MERMAID, cx);
        test.click_label(item, cx);
        test.click(way, cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        test.draw(cx);
        test.press("cmd-b", cx);
        assert!(test.read(cx, |state| state.is_sidebar_collapsed), "{item}");
        test.press("cmd-b", cx);
    }
    test.capture.expect_errors(&[]);
}
