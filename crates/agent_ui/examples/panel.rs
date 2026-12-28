//! The agent panel in a window of its own, wired to an agent that runs as a
//! child process.
//!
//! ```text
//! cargo run -p agent_ui --example panel -- [--cwd <dir>] [--light] [<agent-program> [agent args...]]
//! ```
//!
//! Without an agent program the scriptable fake agent of the `acp` crate is
//! used (this same executable, started with `--fake-agent`). Its prompts are
//! scripts: try `+thought:2 +chunks:5 +tool +permission +plan`, `+forever`
//! (then Stop or Escape), `+crash`, or any plain text. To talk to a real
//! agent pass its command, for example `-- claude-agent-acp`.
//!
//! Log output goes to stderr; set `RUST_LOG`-like filtering with the
//! `AGENT_UI_LOG` environment variable (`debug`, `info`, `warn`; default
//! `info`).

use std::{cell::RefCell, path::PathBuf, process::ExitCode, rc::Rc};

use acp::AgentCommand;
use agent_ui::{
    AcpBackend, AgentBackend, AgentPanelConfig, AgentPanelData, AgentPanelOptions,
    AgentTheme, LocalBackend, agent_panel, ui_event_sender,
};
use floem::{
    Application, IntoView,
    reactive::Scope,
    views::{Decorators, Label},
    window::WindowConfig,
};

const FAKE_AGENT_FLAG: &str = "--fake-agent";

struct Args {
    command: AgentCommand,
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
        Some(program) => AgentCommand::new(program).args(args),
        None => {
            let this = std::env::current_exe()
                .map_err(|err| format!("cannot find this executable: {err}"))?;
            AgentCommand::new(this).arg(FAKE_AGENT_FLAG)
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
    // The backend that runs the agent needs the model to deliver events to, so it goes through a
    // slot.
    let slot: Rc<RefCell<Option<LocalBackend>>> = Rc::default();
    let requests = slot.clone();
    let threads = AcpBackend::new(
        Rc::new(move |request| match requests.borrow().as_ref() {
            Some(backend) => backend.send(request),
            None => tracing::error!("no backend for {request:?}"),
        }),
        args.cwd.clone(),
    );
    let data = AgentPanelData::new(
        Scope::current(),
        Rc::new(threads.clone()),
        AgentPanelOptions::new(args.cwd),
    );

    let events = data.clone();
    let sender = ui_event_sender(move |event| threads.handle_event(event, &events));
    match LocalBackend::spawn(args.command, move |event| sender.send(event)) {
        Ok(backend) => *slot.borrow_mut() = Some(backend),
        Err(err) => {
            return Label::new(format!("Could not start the backend thread: {err}"))
                .style(|s| s.padding(20.0))
                .into_any();
        }
    }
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
    agent_panel(data, config).into_any()
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some(FAKE_AGENT_FLAG) {
        let config =
            acp::fake_agent::Config::from_env_and_args(std::env::args().skip(2));
        let code = acp::fake_agent::run(
            std::io::stdin(),
            std::io::stdout(),
            std::io::stderr(),
            config,
        );
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }

    init_logging();
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}");
            eprintln!(
                "usage: panel [--cwd <dir>] [--light] [<agent-program> [agent args...]]"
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
