//! The start of Aigent: turns the log on, opens the database and then the window.
//!
//! The window waits only for the database. The environment of the login shell comes later, and Claude
//! Code, the first program that needs it, waits for it.

mod crash;
mod error;
mod failure;
mod quit;

use document::LocalCopies;
use lsp::LocalHost;
use std::sync::Arc;
use std::{env, io};

use app_state::{AppState, Layout, Parts};
use backend::LocalBackend;
use db::Database;
use diagnostics::Diagnostics;
use explorer::LocalFiles;
use git::LocalRepositories;
use gpui_kit::{App, AppContext, TaskExt, application, init, open_window};
use grammars::{Grammars, Release};
use paths::Directory;
use process::Environment;
use search::LocalSearcher;
use serde_json::json;
use taskfile::LocalTasks;
use terminal::{LocalShells, Programs};
use thread::ClaudeSettings;
use workbench::Workbench;

use crate::error::Error;

/// Runs the application until its window is closed.
pub fn run() {
    let log = start_log();
    crash::install(log.as_ref().ok().map(Diagnostics::run_file));

    quit::install();

    application().with_assets(ui::Assets).run(move |cx| {
        init(cx);
        ui::init(cx);
        workbench::init(cx);
        workbench::set_version(meta::VERSION, cx);
        // There is one window, and the application ends when it is closed.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        match log {
            Ok(diagnostics) => {
                println!("Log: {}", diagnostics.run_file().display());
                let environment = Environment::of_user();
                start(diagnostics, environment, cx);
            }
            // Without the log the errors would be lost, so nothing else starts.
            Err(error) => {
                eprintln!("the log cannot be written: {error}");
                failure::show(&Error::Log(error), None, cx);
            }
        }
    });
}

fn start_log() -> io::Result<Diagnostics> {
    let environment = json!({
        "version": meta::VERSION,
        "debug": cfg!(debug_assertions),
        "system": env::consts::OS,
    });
    diagnostics::init(&Directory::logs_directory()?, environment)
}

/// Opens the database in the background, and the window once it is open.
fn start(diagnostics: Diagnostics, environment: Environment, cx: &mut App) {
    let opening = cx.background_spawn(async { open_parts(environment) });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok((parts, layout)) => open(parts, layout, diagnostics, cx),
            Err(error) => {
                tracing::error!(
                    error = &error as &dyn std::error::Error,
                    "cannot start"
                );
                failure::show(&error, Some(diagnostics.run_file()), cx);
                cx.on_app_quit(move |_| {
                    diagnostics.finish();
                    async {}
                })
                .detach();
            }
        });
    })
    .detach();
}

fn open_parts(environment: Environment) -> Result<(Parts, Layout), Error> {
    let path = Directory::database_path().map_err(Error::Home)?;
    let grammars = Directory::grammars_directory().map_err(Error::Grammars)?;
    let pages = page::Folders {
        pages: Directory::pages_directory().map_err(Error::Pages)?,
        of_projects: Directory::PROJECT_PAGES.to_string(),
        schemas: Directory::schema_directory().map_err(Error::Pages)?,
    };
    let settings = settings::Places {
        settings: Directory::settings_path().map_err(Error::Home)?,
        keys: Directory::keymap_path().map_err(Error::Home)?,
    };
    let who = format!("{}/{}", meta::NAME, meta::VERSION);
    let grammars =
        Grammars::new(grammars, Release::current(who, environment.clone()));
    let programs = Programs::of_user();
    let tasks = LocalTasks::new(&programs.task, environment.clone());
    let settings = Arc::new(settings::LocalFiles::new(settings));
    let backend = LocalBackend::in_environment(Database::open(&path)?, environment)
        .with_pages(pages)?
        .with_settings(settings.clone());
    let shells = LocalShells::new(backend.roots().clone(), programs);
    let repositories = LocalRepositories::new(backend.roots().clone());
    let backend = backend
        .with_claude(ClaudeSettings::default())?
        .with_workflows()?;
    let layout = Layout::load(&backend);
    let searcher = LocalSearcher::new(backend.roots().clone());
    let files = LocalFiles::new(backend.roots().clone());
    let servers = LocalHost::new(backend.roots().clone());
    let documents =
        LocalCopies::new(backend.roots().clone()).with_grammars(grammars);
    let pages = backend.pages().map(|it| it as Arc<dyn page::Source>);
    let workflows = backend.workflows();
    let workflows = workflows.map(|it| it as Arc<dyn workflow::Engine>);
    let threads = backend.conversations();
    let threads = threads.map(|it| it as Arc<dyn thread::Conversations>);
    let workspaces = backend.workspaces().clone();
    let projects = backend.projects().clone();
    let worktrees = backend.worktrees().clone();
    let parts = Parts {
        workspaces: Arc::new(workspaces),
        projects: Arc::new(projects),
        worktrees: Arc::new(worktrees),
        backend: Arc::new(backend),
        shells: Some(Arc::new(shells)),
        repositories: Some(Arc::new(repositories)),
        searcher: Some(Arc::new(searcher)),
        files: Some(Arc::new(files)),
        pages,
        workflows,
        threads,
        servers: Some(Arc::new(servers)),
        documents: Some(Arc::new(documents)),
        settings: Some(settings),
        tasks: Some(Arc::new(tasks)),
    };
    Ok((parts, layout))
}

fn open(parts: Parts, layout: Layout, diagnostics: Diagnostics, cx: &mut App) {
    match Directory::themes_directory() {
        Ok(folder) => ui::watch_themes(folder, cx),
        Err(error) => tracing::error!(
            error = &error as &dyn std::error::Error,
            "the folder of themes cannot be made"
        ),
    }
    let options = workbench::window_options(layout.place.as_ref(), cx);
    let state = cx.new({
        let diagnostics = diagnostics.clone();
        |cx| AppState::new(parts, diagnostics, layout, cx)
    });
    cx.on_app_quit({
        let state = state.clone();
        move |cx| {
            // The window can be closed within the pause before its layout or a draft is saved.
            let saved = state.update(cx, AppState::save_waiting);
            let diagnostics = diagnostics.clone();
            // The window is gone, and GPUI waits for the rest too short for a language server.
            state.read(cx).end(cx);
            async move {
                saved.await;
                diagnostics.finish();
            }
        }
    })
    .detach();
    // Quit in the Dock closes the window as its button does. The end of the window ends the rest.
    quit::ask(
        {
            let state = state.clone();
            move |cx| {
                let is_safe = state.update(cx, AppState::close_window);
                if !is_safe {
                    // The question is in the window, which can be behind the others.
                    cx.activate(true);
                }
                is_safe
            }
        },
        cx,
    );
    open_window(options, cx, move |window, cx| {
        cx.new(|cx| Workbench::new(state, window, cx))
    })
    .detach_and_log_err(cx);
}
