//! The terminal of Ghostty in a window of its own, without the rest of Aigent.
//!
//! The terminal itself is the library of Ghostty (`libghostty-vt`): what a program prints, the history,
//! keys, the mouse, selections and pictures. Only the window and the drawing are made here, over GPUI.
//! It reads the configuration of the installed application.
//!
//! ```text
//! the shell ── output ──▶ Emulator (a thread) ── Frame ──▶ Surface ──▶ the window
//!     ▲                        │      ▲                       │
//!     └── bytes of keys ───────┘      └────── Command ────────┘
//! ```

mod config;
mod drawing;
mod emulator;
mod error;
mod frame;
mod gamut;
mod keybinds;
mod keys;
mod links;
mod shell;
mod splits;
mod sprites;
mod surface;
#[cfg(test)]
mod tests;
mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::{env, io};

use gpui_kit::{App, application, init};
use tracing_subscriber::fmt;

use crate::config::Config;

/// Opens a window with one terminal and runs until the last window is closed. The first argument can be
/// the folder to start in.
pub fn run() {
    // There is no log of Aigent, its last run would be this one then.
    fmt().with_writer(io::stderr).init();
    let decoder = libghostty_vt::sys::PNG_DECODER.install_with(|| {
        Box::leak(Box::new(libghostty_vt::sys::RustPngDecoder::new()))
    });
    if let Err(error) = decoder {
        tracing::error!("pictures in PNG cannot be shown: {error}");
    }
    application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            init(cx);
            surface::bind_keys(cx);
            start(Config::load(), folder(), cx);
        });
}

fn start(config: Config, folder: PathBuf, cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    window::open(Arc::new(config), folder, cx);
    cx.activate(true);
}

/// That of the argument, or the one that the program was started in.
fn folder() -> PathBuf {
    let current = env::current_dir().unwrap_or_else(|error| {
        tracing::warn!("the current folder is not known: {error}");
        env::home_dir().unwrap_or_else(|| "/".into())
    });
    match env::args_os().nth(1) {
        Some(folder) => current.join(folder),
        None => current,
    }
}
