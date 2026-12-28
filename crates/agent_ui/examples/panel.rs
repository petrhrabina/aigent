//! The agent panel in a window of its own, over a bridge that runs as a child process.
//!
//! ```text
//! cargo run -p agent_ui --example panel -- [--cwd <dir>] [--light] [<bridge> [its arguments...]]
//! ```
//!
//! Without a program the fake bridge of the `bridge` crate is used (this same executable, started
//! with `--fake-bridge`), which talks to no service. Its prompts are scripts: try
//! `+thought +chunks:5 +tool +permission +todo`, `+hold` (then Stop or Escape), `+exit:3`, or any
//! plain text. A real bridge starts Claude.
//!
//! Log output goes to stderr; set the least level with the `AGENT_UI_LOG` environment variable
//! (`debug`, `info`, `warn`; default `info`).

#[allow(dead_code)]
#[path = "../tests/common/live.rs"]
mod live;

use std::{cell::RefCell, path::PathBuf, process::ExitCode, rc::Rc};

use agent_ui::{
    AgentPanelConfig, AgentPanelData, AgentPanelOptions, AgentTheme, agent_panel,
};
use bridge::Command;
use floem::{Application, IntoView, reactive::Scope, window::WindowConfig};
use live::{LiveBridge, ui_events};

const FAKE_BRIDGE_FLAG: &str = "--fake-bridge";

struct Args {
    command: Command,
    cwd: PathBuf,
    light: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1).peekable();
    let mut cwd = None;
    let mut light = false;
    while let Some(arg) = args.next_if(|arg| arg.starts_with("--")) {
        match arg.as_str() {
            "--cwd" => cwd = Some(args.next().ok_or("--cwd needs a value")?),
            "--light" => light = true,
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    let command = match args.next() {
        Some(program) => Command::new(program).args(args),
        None => {
            let this = std::env::current_exe()
                .map_err(|err| format!("cannot find this executable: {err}"))?;
            Command::new(this).args([FAKE_BRIDGE_FLAG, "--agent", ""])
        }
    };
    let cwd = match cwd {
        Some(cwd) => PathBuf::from(cwd),
        None => std::env::current_dir().map_err(|err| format!("no cwd: {err}"))?,
    };
    let cwd = std::path::absolute(&cwd)
        .map_err(|err| format!("cannot make `{}` absolute: {err}", cwd.display()))?;
    Ok(Args {
        command,
        cwd,
        light,
    })
}

fn init_logging() {
    let level = match std::env::var("AGENT_UI_LOG").as_deref() {
        Ok("debug") => tracing::Level::DEBUG,
        Ok("warn") => tracing::Level::WARN,
        Ok("trace") => tracing::Level::TRACE,
        _ => tracing::Level::INFO,
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .init();
}

fn app_view(args: Args) -> impl IntoView {
    // The events need the model, which needs the bridge, so it goes through a slot.
    let slot: Rc<RefCell<Option<(Rc<LiveBridge>, AgentPanelData)>>> = Rc::default();
    let live = slot.clone();
    let emit = ui_events(move |event| {
        let live = live.borrow().clone();
        if let Some((bridge, data)) = live {
            bridge.handle_event(event, &data);
        }
    });
    let bridge = Rc::new(LiveBridge::new(args.command, args.cwd.clone(), emit));
    let data = AgentPanelData::new(
        Scope::current(),
        bridge.clone(),
        AgentPanelOptions::new(args.cwd),
    );
    *slot.borrow_mut() = Some((bridge, data.clone()));
    data.start();

    let theme = if args.light {
        AgentTheme::light()
    } else {
        AgentTheme::dark()
    };
    let config = AgentPanelConfig {
        theme: theme.into_fn(),
        open_path: Rc::new(|path, line| {
            tracing::info!("open {} at line {line:?}", path.display());
        }),
        open_diff: Rc::new(|edit| {
            let [old, new] = edit.parts();
            tracing::info!(
                "open diff of {}: {} -> {} bytes",
                edit.path.display(),
                old.len(),
                new.len()
            );
        }),
        ..AgentPanelConfig::default()
    };
    agent_panel(data, config)
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some(FAKE_BRIDGE_FLAG) {
        let code = bridge::fake_bridge::run(std::env::args().skip(2));
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }

    init_logging();
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}");
            eprintln!(
                "usage: panel [--cwd <dir>] [--light] [<bridge> [its arguments...]]"
            );
            return ExitCode::from(2);
        }
    };
    Application::new()
        .open_window(
            move |_| app_view(args),
            WindowConfig::default()
                .title("Agent Panel")
                .size((480.0, 720.0)),
        )
        .run();
    ExitCode::SUCCESS
}
