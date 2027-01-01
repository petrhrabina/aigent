//! The page of a project: worktrees, threads, runs and what an agent gets.

use std::path::PathBuf;
use thread_view::thread_icon;
use workflow_view::run_status;

use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    tag::Tag,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, TestSupportExt, Window, assets, div, px, relative,
};
use loadable::Loadable;
use page::Scope;
use project::{Project, ProjectId};
use thread::Place;
use ui::{Field, ago, confirm, failed, loading, message, open_form, row, section};
use window::WindowState;
use worktree::New;
use worktree::Worktree;

/// How many documents of the workspace are listed, the rest is only counted. Those of the project are all
/// here, as nothing else leads to them.
const SHOWN_PAGES: usize = 12;

pub struct ProjectView {
    state: Entity<WindowState>,
}

/// The form of a new project, the panel Pages opens it too.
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

impl ProjectView {
    pub fn new(state: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }

    fn header(
        &self,
        project: &Project,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex()
            .w_full()
            // In a narrow center the buttons go below the name.
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .min_w_40()
                    .flex_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_semibold()
                                    .child(project.name.clone()),
                            )
                            .when(project.archived, |this| {
                                this.child(
                                    Tag::secondary().small().child("Archived"),
                                )
                            }),
                    )
                    .child(message(project.description.clone(), cx)),
            )
            .child(self.actions(project, cx))
    }

    fn actions(
        &self,
        project: &Project,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let has_workflows = self.state.read(cx).offers_workflows();
        let workflows = self.state.read(cx).workflows();
        let workflows: Vec<_> = workflows
            .map_or(&[][..], |it| it.read(cx).list().items())
            .iter()
            .map(|workflow| (workflow.id.clone(), workflow.name.clone()))
            .collect();
        let (run_state, rename_state, archive_state) =
            (self.state.clone(), self.state.clone(), self.state.clone());
        let (rename, archive) = (project.clone(), project.clone());

        h_flex()
            .flex_shrink_0()
            .gap_2()
            .child(
                Button::new("edit-project")
                    .small()
                    .icon(assets::IconName::Pencil)
                    .tooltip("Change the name and the description")
                    .on_click(move |_, window, cx| {
                        edit_project(
                            rename_state.clone(),
                            rename.clone(),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new("archive-project")
                    .small()
                    .map(|this| {
                        if project.archived {
                            this.icon(assets::IconName::ArchiveRestore)
                                .tooltip("Unarchive")
                        } else {
                            this.icon(assets::IconName::Archive).tooltip("Archive")
                        }
                    })
                    .on_click(move |_, window, cx| {
                        archive_project(
                            archive_state.clone(),
                            archive.clone(),
                            window,
                            cx,
                        );
                    }),
            )
            .when(has_workflows, |this| {
                this.child(
                    Button::new("run-workflow")
                        .small()
                        .primary()
                        .label("Run workflow")
                        .tooltip("Choose a workflow and say with what it starts")
                        .disabled(project.archived || workflows.is_empty())
                        .dropdown_caret(true)
                        .dropdown_menu(move |menu, _, _| {
                            workflows.iter().fold(menu, |menu, (id, name)| {
                                let (state, id) = (run_state.clone(), id.clone());
                                menu.item(PopupMenuItem::new(name.clone()).on_click(
                                    move |_, _, cx| {
                                        state.update(cx, |state, cx| {
                                            state.ask_to_start(id.clone(), cx);
                                        });
                                    },
                                ))
                            })
                        }),
                )
            })
    }

    fn worktrees(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let state = self.state.read(cx);
        let content = match state.worktrees(cx) {
            Loadable::Loading => loading(cx),
            Loadable::Failed(error) => failed(
                "retry-worktrees",
                error,
                self.retry(WindowState::retry_worktrees),
            ),
            Loadable::Ready(_) => {
                let worktrees = state.worktrees_of(&project.id, cx);
                if worktrees.is_empty() {
                    message(
                        "The project works in the main folder of the workspace.",
                        cx,
                    )
                } else {
                    v_flex()
                        .gap_1()
                        .children(
                            worktrees
                                .into_iter()
                                .map(|it| worktree_row(it, &self.state, cx)),
                        )
                        .into_any_element()
                }
            }
        };

        let (state, id) = (self.state.clone(), project.id.clone());
        let add = Button::new("add-worktree")
            .xsmall()
            .ghost()
            .icon(IconName::Plus)
            .label("Add worktree")
            .tooltip("Work on the project in a folder and a branch of its own")
            .on_click(move |_, window, cx| {
                new_worktree(state.clone(), id.clone(), window, cx);
            });
        section("Worktrees", add, content).into_any_element()
    }

    /// The threads that are the main one of no worktree. Mostly there are none, and the part is not
    /// shown.
    fn threads(&self, project: &Project, cx: &Context<Self>) -> Option<AnyElement> {
        let state = self.state.read(cx);
        if !state.offers_threads() {
            return None;
        }
        let content = match state.placed_threads(cx) {
            Loadable::Loading => loading(cx),
            Loadable::Failed(error) => failed(
                "retry-project-threads",
                &error,
                self.retry(WindowState::retry_threads),
            ),
            Loadable::Ready(_) => {
                let threads = state.other_threads_of(&project.id, cx);
                if threads.is_empty() {
                    return None;
                }
                let rows = threads.into_iter().map(|(thread, place)| {
                    let (entity, id) = (self.state.clone(), thread.id.clone());
                    let folder = match &place {
                        Place::Worktree(_, worktree) => state
                            .find_worktree(worktree, cx)
                            .map_or_else(String::new, |it| it.name.clone()),
                        _ => "Main folder".to_string(),
                    };
                    row(SharedString::from(thread.id.to_string()), cx)
                        .cursor_pointer()
                        .hover(|this| this.bg(cx.theme().muted))
                        .child(thread_icon(thread.status, cx).small())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(thread.title.clone()),
                        )
                        .child(message(folder, cx))
                        .child(message(ago(thread.modified), cx))
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |state, cx| {
                                state.open_thread(id.clone(), cx);
                            });
                        })
                });
                v_flex().gap_1().children(rows).into_any_element()
            }
        };

        Some(section("Other threads", div(), content).into_any_element())
    }

    fn runs(&self, project: &Project, cx: &Context<Self>) -> AnyElement {
        let state = self.state.read(cx);
        let content = match state.runs(cx) {
            None | Some(Loadable::Loading) => loading(cx),
            Some(Loadable::Failed(error)) => failed(
                "retry-project-runs",
                error,
                self.retry(WindowState::retry_workflows),
            ),
            Some(Loadable::Ready(_)) => {
                let runs = state.runs_of(&project.id, cx);
                if runs.is_empty() {
                    message("No workflow has run over the project.", cx)
                } else {
                    let rows = runs.into_iter().map(|run| {
                        let (entity, id) = (self.state.clone(), run.id.clone());
                        row(SharedString::from(run.id.to_string()), cx)
                            .cursor_pointer()
                            .hover(|this| this.bg(cx.theme().muted))
                            .child(
                                div()
                                    .w(px(120.))
                                    .truncate()
                                    .child(run.workflow.name.clone()),
                            )
                            .child(run_status(run))
                            .child(div().flex_1())
                            .when(run.archived, |this| {
                                this.child(message("Archived", cx))
                            })
                            .child(message(ago(run.started), cx))
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |state, cx| {
                                    state.open_run(id.clone(), cx);
                                });
                            })
                    });
                    v_flex().gap_1().children(rows).into_any_element()
                }
            }
        };
        section("Runs", div(), content).into_any_element()
    }

    /// The documentation of the workspace and of the project that an agent gets.
    fn context(&self, cx: &Context<Self>) -> AnyElement {
        let state = self.state.read(cx);
        let content = match state.context(cx) {
            None | Some(Loadable::Loading) => loading(cx),
            Some(Loadable::Failed(error)) => failed(
                "retry-context",
                error,
                self.retry(|state, cx| {
                    if let Some(pages) = state.pages() {
                        pages.update(cx, page::Pages::retry_context);
                    }
                }),
            ),
            Some(Loadable::Ready(pages)) => {
                let of_project = |scope: &Scope| matches!(scope, Scope::Project(_));
                let group = |label: &'static str, is_project: bool| {
                    let pages: Vec<_> = pages
                        .iter()
                        .filter(|it| of_project(&it.scope) == is_project)
                        .collect();
                    let most = if is_project { pages.len() } else { SHOWN_PAGES };
                    let hidden = pages.len().saturating_sub(most);
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(message(format!("{label} · {}", pages.len()), cx))
                        .children(pages.into_iter().take(most).map(|it| {
                            let (entity, it) = (self.state.clone(), it.clone());
                            h_flex()
                                .id(SharedString::from(format!(
                                    "{label}-{}",
                                    it.page.id
                                )))
                                .test_support()
                                .gap_2()
                                .text_sm()
                                .cursor_pointer()
                                .hover(|this| this.text_color(cx.theme().link))
                                .child(
                                    Icon::new(assets::IconName::FileText).xsmall(),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(it.page.title.clone()),
                                )
                                .on_click(move |_, _, cx| {
                                    let it = it.clone();
                                    entity.update(cx, |state, cx| {
                                        state.open_page(it.scope, it.page, cx);
                                    });
                                })
                        }))
                        .when(hidden > 0, |this| {
                            this.child(message(format!("and {hidden} more"), cx))
                        })
                };
                h_flex()
                    .items_start()
                    .gap_6()
                    .child(group("From the project", true))
                    .child(group("From the workspace", false))
                    .into_any_element()
            }
        };
        section("Agent context", div(), content).into_any_element()
    }

    fn retry(
        &self,
        retry: impl Fn(&mut WindowState, &mut Context<WindowState>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |_, _, cx| state.update(cx, &retry)
    }
}

fn edit_project(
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

/// A branch that exists is checked out, another one is made.
fn new_worktree(
    state: Entity<WindowState>,
    project: ProjectId,
    window: &mut Window,
    cx: &mut App,
) {
    state.read(cx).note("open form", "new worktree");
    let field = |label, placeholder| Field {
        label,
        placeholder,
        value: String::new(),
    };
    let fields = vec![
        field("Branch", "invoice-export, a new one or one that exists"),
        field(
            "A new branch begins at",
            "The last commit of the main folder",
        ),
        field("Folder", ".claude/worktrees, by the name of the branch"),
    ];
    open_form(
        "New worktree",
        "Add",
        fields,
        move |mut values, cx| {
            let mut last = || {
                let value = values.pop().unwrap_or_default();
                Some(value.trim().to_string()).filter(|it| !it.is_empty())
            };
            let (folder, from) = (last(), last());
            let new = New {
                project: project.clone(),
                branch: last().unwrap_or_default(),
                from,
                folder: folder.map(PathBuf::from),
            };
            state.update(cx, |state, cx| state.add_worktree(new, cx))
        },
        window,
        cx,
    );
}

/// A return from the archive takes nothing away, so it asks only before archiving.
fn archive_project(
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

/// A worktree with its main thread, a click opens that. One in no project offers to be put in one.
pub fn worktree_row(
    worktree: &Worktree,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let thread = data.main_thread_of(worktree, cx);
    let is_removed = data.is_removed(&worktree.id, cx);
    let id = |action: &str| SharedString::from(format!("{action}-{}", worktree.id));
    let tag = |text: &'static str| Tag::warning().outline().small().child(text);
    let (opening, removing) = (state.clone(), state.clone());
    let (opened, removed) = (worktree.id.clone(), worktree.id.clone());

    row(id("worktree"), cx)
        .test_support()
        .when(worktree.missing || is_removed, |this| this.opacity(0.6))
        .when(!is_removed, |this| {
            this.cursor_pointer()
                .hover(|this| this.bg(cx.theme().muted))
                .on_click(move |_, _, cx| {
                    opening.update(cx, |state, cx| {
                        state.open_worktree(opened.clone(), cx);
                    });
                })
        })
        .child(Icon::new(assets::IconName::GitBranch).small())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(worktree.branch.clone()))
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(worktree.cwd.display().to_string()),
                ),
        )
        .children(thread.map(|thread| {
            h_flex()
                .max_w(relative(0.5))
                .min_w_0()
                .gap_2()
                .child(thread_icon(thread.status, cx).small())
                .child(div().min_w_0().truncate().child(thread.title.clone()))
                .child(message(ago(thread.modified), cx))
        }))
        .when(worktree.missing, |this| {
            this.child(tag("The folder is missing"))
        })
        .when(worktree.locked.is_some(), |this| this.child(tag("Locked")))
        .when(is_removed, |this| this.child(message("Removing…", cx)))
        .when(worktree.project.is_none() && !is_removed, |this| {
            this.child(move_to_project(worktree, state, cx))
        })
        .when(!is_removed, |this| {
            this.child(
                Button::new(id("remove"))
                    .xsmall()
                    .ghost()
                    .icon(assets::IconName::Trash)
                    .tooltip("Remove the worktree, first it says what would be lost")
                    .on_click(move |_, _, cx| {
                        // A click would open the worktree as well.
                        cx.stop_propagation();
                        removing.update(cx, |state, cx| {
                            state.remove_worktree(&removed, cx);
                        });
                    }),
            )
        })
}

fn move_to_project(
    worktree: &Worktree,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let projects = state.read(cx).projects(cx).items().iter();
    let projects = projects.filter(|it| !it.archived);
    let projects: Vec<_> = projects
        .map(|it| (it.id.clone(), it.name.clone()))
        .collect();
    let (state, moved) = (state.clone(), worktree.id.clone());
    let button = SharedString::from(format!("move-{}", worktree.id));
    // The click that opens the menu must not open the worktree.
    div()
        .id(SharedString::from(format!("move-place-{}", worktree.id)))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            Button::new(button)
                .xsmall()
                .ghost()
                .label("Move to project")
                .tooltip("Put the worktree and its threads in a project")
                .disabled(projects.is_empty())
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    projects.iter().fold(menu, |menu, (id, name)| {
                        let (state, moved) = (state.clone(), moved.clone());
                        let id = id.clone();
                        menu.item(PopupMenuItem::new(name.clone()).on_click(
                            move |_, _, cx| {
                                state.update(cx, |state, cx| {
                                    let project = Some(id.clone());
                                    state.assign_worktree(
                                        moved.clone(),
                                        project,
                                        cx,
                                    );
                                });
                            },
                        ))
                    })
                }),
        )
}

impl Render for ProjectView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let page = div().id("project").size_full().overflow_y_scroll();
        let Some(project) = state.current_project(cx) else {
            return page.child(match state.projects(cx) {
                Loadable::Failed(error) => failed(
                    "retry-projects",
                    error,
                    self.retry(WindowState::retry_projects),
                ),
                Loadable::Loading => loading(cx),
                Loadable::Ready(_) => message("The project does not exist.", cx),
            });
        };
        page.child(
            v_flex()
                .w_full()
                .gap_6()
                .pb_4()
                .child(self.header(project, cx))
                .child(self.worktrees(project, cx))
                .children(self.threads(project, cx))
                .when(state.offers_workflows(), |this| {
                    this.child(self.runs(project, cx))
                })
                .when(state.offers_pages(), |this| this.child(self.context(cx))),
        )
    }
}
