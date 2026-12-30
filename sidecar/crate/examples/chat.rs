//! A conversation in the terminal, driven as an agent panel would drive it.
//!
//! `cargo run --example chat -- [--resume ID]`, then `/stop`, `/model NAME`, `/threads` and `/quit`.

#![expect(
    clippy::unwrap_used,
    reason = "a tool of a developer, a panic says where it failed"
)]

use std::{error::Error, io::Write, thread};

use claude_agent::{
    Block, Claude, Event, Message, Options, Page, Permission, Settings, SystemPrompt,
};
use futures::{StreamExt, channel::mpsc, executor::block_on, select};

fn main() -> Result<(), Box<dyn Error>> {
    block_on(chat())
}

async fn chat() -> Result<(), Box<dyn Error>> {
    let folder = std::env::current_dir()?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    let resume = match args.as_slice() {
        [flag, id] if flag == "--resume" => Some(id.clone()),
        _ => None,
    };
    let claude = Claude::start(Settings::default()).await?;
    let (session, mut events, about) = claude
        .open(Options {
            cwd: Some(folder.clone()),
            system_prompt: Some(SystemPrompt::ClaudeCode { append: None }),
            resume,
            include_partial_messages: true,
            asks_permission: true,
            disallowed_tools: vec!["AskUserQuestion".to_owned()],
            ..Options::default()
        })
        .await?;
    let models: Vec<_> = about
        .models
        .iter()
        .map(|model| model.value.as_str())
        .collect();

    println!("Models: {}", models.join(", "));

    let mut lines = read_lines();
    let mut asked: Option<Permission> = None;

    prompt("> ");

    loop {
        select! {
            event = events.select_next_some() => match event {
                Event::Message(message) => show(&message),
                Event::Permission(permission) => {
                    println!("\n[{}] {}", permission.tool_name, permission.input);
                    prompt("Allow? y/n ");
                    // A second question at once is denied by dropping the first one.
                    asked = Some(permission);
                }
                // Not asked for in the options.
                Event::Elicitation(_) => {}
                Event::Withdrawn(id) => {
                    asked.take_if(|permission| permission.id == id);
                }
                Event::Closed(error) => {
                    println!("{}", error.unwrap_or_else(|| "Closed".to_owned()));
                    return Ok(());
                }
            },
            line = lines.next() => {
                let Some(line) = line else { return Ok(()) };

                if let Some(permission) = asked.take_if(|_| !line.starts_with('/')) {
                    if line.trim() == "y" {
                        permission.allow();
                    } else {
                        permission.deny("The user said no");
                    }
                    continue;
                }

                match line.split_once(' ').unwrap_or((&line, "")) {
                    ("/quit", _) => return Ok(()),
                    ("/stop", _) => session.interrupt().await?,
                    ("/model", name) => {
                        session.set_model(Some(name)).await?;
                        prompt("> ");
                    }
                    ("/threads", _) => {
                        let page = Page { limit: Some(10), ..Page::default() };

                        for thread in claude.conversations(folder.clone()).list(page).await? {
                            println!("{} {}", thread.session_id, thread.summary);
                        }
                        prompt("> ");
                    }
                    ("", _) => prompt("> "),
                    _ => {
                        session.send(line).await?;
                    }
                }
            }
        }
    }
}

fn show(message: &Message) {
    match message {
        Message::Stream(piece) => prompt(piece.text().unwrap_or_default()),
        // The text was already shown as it came.
        Message::Assistant(answer) => {
            for block in &answer.message.content {
                if let Block::ToolUse { name, input, .. } = block {
                    println!("\n→ {name} {input}");
                }
            }
        }
        Message::Result(result) => {
            println!("\n[{} · {:.4} USD]", result.subtype, result.total_cost_usd);
            prompt("> ");
        }
        _ => {}
    }
}

fn prompt(text: &str) {
    print!("{text}");
    std::io::stdout().flush().unwrap();
}

fn read_lines() -> mpsc::UnboundedReceiver<String> {
    let (sender, lines) = mpsc::unbounded();

    thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if sender.unbounded_send(line).is_err() {
                return;
            }
        }
    });

    lines
}
