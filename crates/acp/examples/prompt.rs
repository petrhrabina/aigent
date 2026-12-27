//! Manual smoke test: runs one prompt against an ACP agent and prints every
//! event.
//!
//! ```text
//! cargo run -p acp --example prompt -- <agent-program> [agent args...] \
//!     --cwd <dir> --prompt "<text>" [--allow]
//! ```
//!
//! Everything before the first of `--cwd`, `--prompt` and `--allow` is the
//! agent command. Permission requests are printed and rejected unless
//! `--allow` is given, in which case the first "allow" option is chosen.
//! The process exits with 0 when the turn ends with `end_turn`, 1 for any
//! other stop reason and 2 when something failed.
//!
//! Against the fake agent of this crate:
//!
//! ```text
//! cargo build -p acp --features test-support --bin fake_acp_agent
//! cargo run -p acp --example prompt -- target/debug/fake_acp_agent \
//!     --cwd "$PWD" --prompt "+thought:1 +chunks:3 +tool +permission +plan"
//! ```

use std::{path::PathBuf, process::ExitCode, time::Duration};

use acp::{
    AgentCommand, Connection, ContentBlock, Event, Implementation,
    InitializeRequest, PermissionOutcome, SessionUpdate, StopReason,
    ToolCallContent,
};

struct Args {
    command: AgentCommand,
    cwd: PathBuf,
    prompt: String,
    allow: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1).peekable();
    let is_own = |arg: &str| matches!(arg, "--cwd" | "--prompt" | "--allow");

    let program = match args.next() {
        Some(program) if !is_own(&program) => program,
        _ => return Err("missing <agent-program>".to_string()),
    };
    let mut command = AgentCommand::new(program);
    while let Some(arg) = args.next_if(|arg| !is_own(arg)) {
        command = command.arg(arg);
    }

    let mut cwd = None;
    let mut prompt = None;
    let mut allow = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cwd" => cwd = Some(args.next().ok_or("--cwd needs a value")?),
            "--prompt" => {
                prompt = Some(args.next().ok_or("--prompt needs a value")?)
            }
            "--allow" => allow = true,
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    let cwd = match cwd {
        Some(cwd) => PathBuf::from(cwd),
        None => std::env::current_dir().map_err(|err| format!("no cwd: {err}"))?,
    };
    let cwd = std::path::absolute(&cwd)
        .map_err(|err| format!("cannot make `{}` absolute: {err}", cwd.display()))?;
    Ok(Args {
        command,
        cwd,
        prompt: prompt.ok_or("missing --prompt <text>")?,
        allow,
    })
}

fn describe(block: &ContentBlock) -> String {
    match block {
        ContentBlock::Text(text) => text.text.clone(),
        other => format!("<{}>", other.kind().unwrap_or("unknown content")),
    }
}

fn print_update(update: &SessionUpdate) {
    match update {
        SessionUpdate::AgentMessageChunk(chunk) => {
            println!("[message] {}", describe(&chunk.content))
        }
        SessionUpdate::AgentThoughtChunk(chunk) => {
            println!("[thought] {}", describe(&chunk.content))
        }
        SessionUpdate::UserMessageChunk(chunk) => {
            println!("[user] {}", describe(&chunk.content))
        }
        SessionUpdate::ToolCall(call) => println!(
            "[tool {}] {} ({}, {})",
            call.tool_call_id, call.title, call.kind, call.status
        ),
        SessionUpdate::ToolCallUpdate(update) => {
            let status = update.status.as_ref().map(ToString::to_string);
            println!(
                "[tool {}] -> {}",
                update.tool_call_id,
                status.as_deref().unwrap_or("(no status change)")
            );
            for content in update.content.iter().flatten() {
                match content {
                    ToolCallContent::Content(block) => {
                        println!("    {}", describe(&block.content))
                    }
                    ToolCallContent::Diff(diff) => println!(
                        "    diff {} ({} -> {} bytes)",
                        diff.path.display(),
                        diff.old_text.as_ref().map_or(0, String::len),
                        diff.new_text.len()
                    ),
                    other => println!("    {other:?}"),
                }
            }
        }
        SessionUpdate::Plan(plan) => {
            println!("[plan]");
            for entry in &plan.entries {
                println!(
                    "    [{}] {} ({})",
                    entry.status, entry.content, entry.priority
                );
            }
        }
        SessionUpdate::AvailableCommandsUpdate(commands) => {
            let names: Vec<_> = commands
                .available_commands
                .iter()
                .map(|command| format!("/{}", command.name))
                .collect();
            println!("[commands] {}", names.join(" "));
        }
        SessionUpdate::CurrentModeUpdate(mode) => {
            println!("[mode] {}", mode.current_mode_id)
        }
        SessionUpdate::ConfigOptionUpdate(config) => {
            println!("[config] {} option(s)", config.config_options.len())
        }
        SessionUpdate::UsageUpdate(usage) => {
            println!("[usage] {} / {} tokens", usage.used, usage.size)
        }
        SessionUpdate::SessionInfoUpdate(info) => {
            println!("[session] title: {:?}", info.title)
        }
        SessionUpdate::Unknown(raw) => println!("[unknown update] {raw}"),
    }
}

fn run(args: Args) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let timeout = Duration::from_secs(60);
    let (client, events) = Connection::spawn(args.command)?;
    println!("[agent] pid {:?}", client.pid());

    let init = client
        .initialize(InitializeRequest::new(Implementation::new(
            "acp-example",
            env!("CARGO_PKG_VERSION"),
        )))
        .wait_timeout(timeout)?;
    println!(
        "[initialize] protocol {} agent {:?} auth methods {:?}",
        init.protocol_version,
        init.agent_info
            .map(|info| format!("{} {}", info.name, info.version)),
        init.auth_methods.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
    if init.protocol_version != acp::PROTOCOL_VERSION {
        return Err("agent does not speak ACP version 1".into());
    }

    let session = client.new_session(&args.cwd).wait_timeout(timeout)?;
    let session_id = session.session_id;
    println!("[session] {session_id} in {}", args.cwd.display());
    client.prompt(&session_id, vec![ContentBlock::text(args.prompt)])?;

    let mut code = ExitCode::from(2);
    for event in events {
        match event {
            Event::SessionUpdate { update, .. } => print_update(&update),
            Event::PermissionRequest {
                request_id,
                tool_call,
                options,
                ..
            } => {
                println!(
                    "[permission {request_id}] {}",
                    tool_call.title.as_deref().unwrap_or("(untitled tool call)")
                );
                for option in &options {
                    println!(
                        "    {} = {} ({})",
                        option.option_id, option.name, option.kind
                    );
                }
                let choice = options
                    .iter()
                    .find(|option| option.kind.is_allow() == args.allow);
                let outcome = match choice {
                    Some(option) => {
                        println!("    -> choosing {}", option.option_id);
                        PermissionOutcome::selected(option.option_id.clone())
                    }
                    None => {
                        println!("    -> no matching option, cancelling");
                        PermissionOutcome::Cancelled
                    }
                };
                client.respond_permission(request_id, outcome)?;
            }
            Event::PromptFinished { result, .. } => {
                match result {
                    Ok(response) => {
                        println!("[finished] stop reason: {}", response.stop_reason);
                        code = if response.stop_reason == StopReason::EndTurn {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::from(1)
                        };
                    }
                    Err(error) => println!("[finished] error: {error}"),
                }
                client.shutdown();
            }
            Event::Notification { method, params } => {
                println!("[notification] {method} {params}")
            }
            Event::Stderr(line) => println!("[stderr] {line}"),
            Event::Exited { status, expected } => {
                let status = status.map(|status| status.to_string());
                println!(
                    "[exited] {} ({})",
                    status.as_deref().unwrap_or("no status"),
                    if expected { "expected" } else { "UNEXPECTED" }
                );
                break;
            }
        }
    }
    Ok(code)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!(
                "usage: prompt <agent-program> [agent args...] --cwd <dir> \
                 --prompt <text> [--allow]"
            );
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(2)
        }
    }
}
