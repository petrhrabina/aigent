//! The start of Aigent: turns the log on, opens the database and then the window.
//!
//! The window waits only for the database. The environment of the login shell comes later, and Claude
//! Code, the first program that needs it, waits for it.

mod crash;
mod environment;
mod failure;
mod quit;

use std::{env, error::Error, io, sync::Arc};

use app_state::{AppState, Layout};
use backend::{
    ClaudeSettings, ConfigurationFiles, LocalBackend, PageFolders, ShellSettings,
};
use diagnostics::Diagnostics;
use domain::{Backend, BackendError};
use environment::Known;
use gpui_kit::*;
use grammars::{Grammars, Release};
use paths::Directory;
use serde_json::json;
use store::Store;
use workbench::Workbench;

/// Runs the application until its window is closed.
pub fn run() {
    let log = start_log();
    crash::install(log.as_ref().ok().map(Diagnostics::run_file));

    quit::install();

    // `AllAssets` has every icon of Lucide, the basic `Assets` only those of the components.
    application().with_assets(assets::AllAssets).run(move |cx| {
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
                let environment = environment::load(cx);
                start(diagnostics, environment, cx);
            }
            // Without the log the errors would be lost, so nothing else starts.
            Err(error) => {
                eprintln!("the log cannot be written: {error}");
                let error = BackendError::failed("The log cannot be written", error);
                failure::show(&error, None, cx);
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
fn start(diagnostics: Diagnostics, environment: Known, cx: &mut App) {
    let opening = cx.background_spawn(async { open_backend(environment) });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok((backend, layout)) => open(backend, layout, diagnostics, cx),
            Err(error) => {
                tracing::error!(error = &error as &dyn Error, "cannot start");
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

fn open_backend(environment: Known) -> domain::Result<(Arc<dyn Backend>, Layout)> {
    let no_home = |error| {
        BackendError::failed("The home folder of Aigent cannot be used", error)
    };
    let path = Directory::database_path().map_err(no_home)?;
    let grammars = Directory::grammars_directory().map_err(|error| {
        BackendError::failed("The folder for grammars cannot be made", error)
    })?;
    let no_folder =
        |error| BackendError::failed("The folders for pages cannot be made", error);
    let pages = PageFolders {
        pages: Directory::pages_directory().map_err(no_folder)?,
        of_projects: Directory::PROJECT_PAGES.to_string(),
        schemas: Directory::schema_directory().map_err(no_folder)?,
    };
    let files = ConfigurationFiles {
        settings: Directory::settings_path().map_err(no_home)?,
        keys: Directory::keymap_path().map_err(no_home)?,
    };
    let who = format!("{}/{}", meta::NAME, meta::VERSION);
    let grammars = Grammars::new(grammars, Release::current(who));
    let backend = LocalBackend::new(Store::open(&path)?)
        .with_grammars(grammars)
        .with_shell(ShellSettings::of_user())
        .with_environment(environment.clone())
        .with_pages(pages)?
        .with_configuration(files);
    let backend = backend.with_claude(ClaudeSettings {
        environment,
        ..ClaudeSettings::default()
    })?;
    let layout = Layout::load(&backend);
    Ok((Arc::new(backend), layout))
}

fn open(
    backend: Arc<dyn Backend>,
    layout: Layout,
    diagnostics: Diagnostics,
    cx: &mut App,
) {
    match Directory::themes_directory() {
        Ok(folder) => ui::watch_themes(folder, cx),
        Err(error) => tracing::error!(
            error = &error as &dyn Error,
            "the folder of themes cannot be made"
        ),
    }
    let options = workbench::window_options(layout.place.as_ref(), cx);
    let state = cx.new({
        let diagnostics = diagnostics.clone();
        |cx| AppState::new(backend, diagnostics, layout, cx)
    });
    cx.on_app_quit({
        let state = state.clone();
        move |cx| {
            // The window can be closed within the pause before its layout or a draft is saved.
            let saved = state.update(cx, AppState::save_waiting);
            let diagnostics = diagnostics.clone();
            // The window is gone, and GPUI waits for the rest too short for a language server.
            state.read(cx).backend().end();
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
