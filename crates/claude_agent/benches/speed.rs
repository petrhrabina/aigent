//! How long everything but Claude takes. `StandInClaude` answers at once, but it is run by Bun, so
//! most of `open` is the start of Bun.

#![expect(
    clippy::unwrap_used,
    reason = "a tool of a developer, a panic says where it failed"
)]

use std::{path::Path, time::Instant};

use claude_agent::{Claude, Event, Message, Options, Settings};
use futures::{StreamExt, executor::block_on};

fn main() {
    let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../sidecar/claude/src/testing.ts");
    let settings = Settings {
        claude_code: Some(stand_in),
        ..Settings::default()
    };

    block_on(async {
        // The first start may unpack the sidecar.
        drop(Claude::start(settings.clone()).await.unwrap());

        let mut starts = vec![];
        let mut opens = vec![];
        let mut turns = vec![];

        for _ in 0..20 {
            let time = Instant::now();
            let claude = Claude::start(settings.clone()).await.unwrap();

            starts.push(time.elapsed());

            let time = Instant::now();
            let options = Options {
                setting_sources: Some(vec![]),
                ..Options::default()
            };
            let (session, mut events, _) = claude.open(options).await.unwrap();

            opens.push(time.elapsed());

            for _ in 0..200 {
                let time = Instant::now();

                session.send("echo hi").await.unwrap();

                while !matches!(
                    events.next().await,
                    Some(Event::Message(Message::Result(_)))
                ) {}

                turns.push(time.elapsed());
            }
        }

        for (name, mut times) in
            [("start", starts), ("open", opens), ("turn", turns)]
        {
            times.sort();
            println!("{name:<6} {:>10.2?}", times[times.len() / 2]);
        }
    });
}
