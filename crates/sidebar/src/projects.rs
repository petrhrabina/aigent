//! The forms and the question about a project.

use gpui_kit::{App, AppContext, Entity, Window};
use project::Project;
use ui::{Field, confirm, open_form};
use window::WindowState;

/// The form of a new project, the button in the panel and a command open it.
pub fn new_project(state: Entity<WindowState>, window: &mut Window, cx: &mut App) {
    let fields = vec![
        Field {
            label: "Name",
            placeholder: "Invoice export",
            value: String::new(),
        },
        Field {
            label: "Description",
            placeholder: "What the project is about",
            value: String::new(),
        },
    ];
    state.read(cx).note("open form", "new project");
    open_form(
        "New project",
        "Create",
        fields,
        move |mut values, cx| {
            let description = values.pop().unwrap_or_default();
            let name = values.pop().unwrap_or_default();
            state.update(cx, |state, cx| state.create_project(name, description, cx))
        },
        window,
        cx,
    );
}

/// The form with the name and the description.
pub(crate) fn edit_project(
    state: Entity<WindowState>,
    project: Project,
    window: &mut Window,
    cx: &mut App,
) {
    state.read(cx).note("open form", "edit project");
    let fields = vec![
        Field {
            label: "Name",
            placeholder: "",
            value: project.name.clone(),
        },
        Field {
            label: "Description",
            placeholder: "What the project is about",
            value: project.description.clone(),
        },
    ];
    open_form(
        "Edit project",
        "Save",
        fields,
        move |mut values, cx| {
            let description = values.pop().unwrap_or_default();
            let name = values.pop().unwrap_or_default();
            let id = &project.id;
            let renamed = (name != project.name).then(|| {
                state.update(cx, |state, cx| {
                    state.rename_project(id.clone(), name, cx)
                })
            });
            let described = (description != project.description).then(|| {
                state.update(cx, |state, cx| {
                    state.describe_project(id.clone(), description, cx)
                })
            });
            cx.background_spawn(async move {
                for change in [renamed, described].into_iter().flatten() {
                    change.await?;
                }
                Ok::<_, project::Error>(())
            })
        },
        window,
        cx,
    );
}

/// A return from the archive takes nothing away, so it asks only before archiving.
pub(crate) fn archive_project(
    state: Entity<WindowState>,
    project: Project,
    window: &mut Window,
    cx: &mut App,
) {
    let archive = move |is_archived: bool, cx: &mut App| {
        state.update(cx, |state, cx| {
            state.set_project_archived(project.id.clone(), is_archived, cx);
        });
    };
    if project.archived {
        return archive(false, cx);
    }
    confirm(
        "Archive project",
        format!(
            "“{}” moves to the archive. Its pages and threads stay.",
            project.name
        ),
        "Archive",
        move |cx| archive(true, cx),
        window,
        cx,
    );
}
