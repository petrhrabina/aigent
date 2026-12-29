//! The start of Aigent: turns the log on, makes the backend and opens the window.

use std::{env, error::Error, io, process::ExitCode, sync::Arc};

use app_state::AppState;
use diagnostics::Diagnostics;
use domain::Backend;
use gpui_kit::*;
use paths::Directory;
use serde_json::json;
use workbench::Workbench;

/// Runs the application until its window is closed.
pub fn run() -> ExitCode {
    // Without the log the errors would be lost, so the application does not start at all.
    let diagnostics = match start_log() {
        Ok(diagnostics) => diagnostics,
        Err(error) => {
            eprintln!("cannot write the log: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("Log: {}", diagnostics.run_file().display());

    match backend() {
        Ok(backend) => {
            open(backend, diagnostics);
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(error = &error as &dyn Error, "cannot start");
            eprintln!("cannot start: {error}");
            diagnostics.finish();
            ExitCode::FAILURE
        }
    }
}

fn start_log() -> io::Result<Diagnostics> {
    let environment = json!({
        "version": meta::VERSION,
        "debug": cfg!(debug_assertions),
        "system": env::consts::OS,
    });
    diagnostics::init(&Directory::logs_directory()?, environment)
}

/// The made-up world of `mock_backend`. The package that brings the real backend puts it here, for
/// every build, and takes the feature `mock` away.
#[cfg(feature = "mock")]
fn backend() -> io::Result<Arc<dyn Backend>> {
    use std::time::Duration;

    use mock_backend::MockBackend;

    /// How long each answer takes, in milliseconds.
    const DELAY: &str = "AIGENT_MOCK_DELAY_MS";
    // Loading can be seen by then, and is not in the way.
    let delay = match env::var(DELAY) {
        Ok(text) => text.parse().map_err(|error| {
            io::Error::other(format!("{DELAY}={text} is not a number: {error}"))
        })?,
        Err(env::VarError::NotPresent) => 100,
        Err(error) => return Err(io::Error::other(error)),
    };
    Ok(Arc::new(MockBackend::new(Duration::from_millis(delay))))
}

/// There is no real backend yet, see the one above.
#[cfg(not(feature = "mock"))]
fn backend() -> io::Result<Arc<dyn Backend>> {
    Err(io::Error::other(
        "this build has no backend yet, `task run` starts one with made-up data",
    ))
}

fn open(backend: Arc<dyn Backend>, diagnostics: Diagnostics) {
    let finished = diagnostics.clone();
    // `AllAssets` has every icon of Lucide, the basic `Assets` only those of the components.
    application().with_assets(assets::AllAssets).run(move |cx| {
        init(cx);
        ui::apply_theme(cx);
        workbench::init(cx);

        cx.on_app_quit(move |_| {
            finished.finish();
            async {}
        })
        .detach();
        // There is one window, and the application ends when it is closed.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1440.), px(900.)),
                cx,
            )),
            ..workbench::window_options()
        };
        open_window(options, cx, move |window, cx| {
            let state = cx.new(|cx| AppState::new(backend, diagnostics, cx));
            cx.new(|cx| Workbench::new(state, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
