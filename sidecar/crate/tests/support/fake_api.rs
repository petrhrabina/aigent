//! The Messages API on this computer. The real Claude Code speaks to it, so everything but the
//! model is real and nothing is paid for.

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use serde_json::{Value, json};

/// What the model does with one request.
pub enum Reply {
    /// Answers with these blocks of the Messages API.
    Blocks(Vec<Value>),
    /// Begins a text and never ends it.
    Endless(&'static str),
}

/// Answers requests one after another as it was planned, then refuses them.
pub struct FakeApi {
    pub url: String,
    replies: Arc<Mutex<VecDeque<Reply>>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

pub fn text(text: &str) -> Reply {
    Reply::Blocks(vec![json!({ "type": "text", "text": text })])
}

pub fn tool(name: &str, input: &Value) -> Reply {
    let id = format!("toolu_{name}");

    Reply::Blocks(vec![
        json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
    ])
}

impl FakeApi {
    pub fn start(replies: impl IntoIterator<Item = Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let replies =
            Arc::new(Mutex::new(replies.into_iter().collect::<VecDeque<_>>()));
        let requests = Arc::new(Mutex::new(vec![]));
        let planned = Arc::clone(&replies);
        let seen = Arc::clone(&requests);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (replies, seen) = (Arc::clone(&planned), Arc::clone(&seen));

                thread::spawn(move || serve(stream, &replies, &seen));
            }
        });

        Self {
            url,
            replies,
            requests,
        }
    }

    /// Adds a reply to the planned ones.
    pub fn plan(&self, reply: Reply) {
        self.replies.lock().unwrap().push_back(reply);
    }

    /// The bodies of the requests so far.
    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

/// Speaks just enough HTTP for one request. An error means that Claude Code has hung up.
fn serve(
    stream: TcpStream,
    replies: &Mutex<VecDeque<Reply>>,
    seen: &Mutex<Vec<Value>>,
) -> Option<()> {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    let mut length = 0;

    reader.read_line(&mut first).ok()?;

    loop {
        let mut header = String::new();

        reader.read_line(&mut header).ok()?;

        let header = header.trim().to_lowercase();

        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
    }

    let mut body = vec![0; length];

    reader.read_exact(&mut body).ok()?;

    let mut stream = reader.into_inner();

    if !first.starts_with("POST /v1/messages?")
        && !first.starts_with("POST /v1/messages ")
    {
        return respond(&mut stream, 404, "application/json", "{}");
    }

    let request: Value = serde_json::from_slice(&body).ok()?;
    let model = request["model"].clone();

    seen.lock().unwrap().push(request);

    let reply = replies.lock().unwrap().pop_front();

    match reply {
        Some(Reply::Blocks(blocks)) => {
            let is_tool = blocks.iter().any(|block| block["type"] == "tool_use");
            let events: String = blocks
                .iter()
                .enumerate()
                .map(|(index, block)| {
                    begin(index, block)
                        + &event(
                            &json!({ "type": "content_block_stop", "index": index }),
                        )
                })
                .collect();
            let end = json!({
                "type": "message_delta",
                "delta": { "stop_reason": if is_tool { "tool_use" } else { "end_turn" }, "stop_sequence": null },
                "usage": { "output_tokens": 5 },
            });
            let events = start(&model)
                + &events
                + &event(&end)
                + &event(&json!({ "type": "message_stop" }));

            respond(&mut stream, 200, "text/event-stream", &events)
        }
        Some(Reply::Endless(text)) => {
            let events =
                start(&model) + &begin(0, &json!({ "type": "text", "text": text }));

            respond(&mut stream, 200, "text/event-stream", &events)?;
            // Until Claude Code hangs up.
            stream.read_exact(&mut [0]).ok()
        }
        None => {
            let error = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "Refused by the test" } });

            respond(&mut stream, 400, "application/json", &error.to_string())
        }
    }
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    kind: &str,
    body: &str,
) -> Option<()> {
    let head = format!(
        "HTTP/1.1 {status} Status\r\ncontent-type: {kind}\r\nrequest-id: req_test\r\nconnection: close\r\n\r\n"
    );

    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(body.as_bytes()).ok()?;
    stream.flush().ok()
}

fn event(data: &Value) -> String {
    format!(
        "event: {}\ndata: {data}\n\n",
        data["type"].as_str().unwrap()
    )
}

fn start(model: &Value) -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);

    // Claude Code puts together what has the same id.
    let id = format!("msg_{}", LAST.fetch_add(1, Ordering::Relaxed));
    let message = json!({
        "id": id, "type": "message", "role": "assistant", "model": model, "content": [],
        "stop_reason": null, "stop_sequence": null,
        "usage": { "input_tokens": 100, "output_tokens": 1 },
    });

    event(&json!({ "type": "message_start", "message": message }))
}

/// Sends a block in pieces, as the API does.
fn begin(index: usize, block: &Value) -> String {
    let (empty, deltas) = match block["type"].as_str().unwrap() {
        "text" => (
            json!({ "type": "text", "text": "" }),
            pieces(&block["text"], "text_delta", "text"),
        ),
        "thinking" => (
            json!({ "type": "thinking", "thinking": "", "signature": "" }),
            [
                pieces(&block["thinking"], "thinking_delta", "thinking"),
                vec![json!({ "type": "signature_delta", "signature": "c2lnbmF0dXJl" })],
            ]
            .concat(),
        ),
        _ => {
            let mut empty = block.clone();

            empty["input"] = json!({});
            (
                empty,
                pieces(
                    &json!(block["input"].to_string()),
                    "input_json_delta",
                    "partial_json",
                ),
            )
        }
    };
    let start = json!({ "type": "content_block_start", "index": index, "content_block": empty });

    event(&start)
        + &deltas
            .iter()
            .map(|delta| {
                event(&json!({ "type": "content_block_delta", "index": index, "delta": delta }))
            })
            .collect::<String>()
}

fn pieces(whole: &Value, kind: &str, field: &str) -> Vec<Value> {
    let letters: Vec<_> = whole.as_str().unwrap().chars().collect();

    letters
        .chunks(7)
        .map(
            |piece| json!({ "type": kind, field: piece.iter().collect::<String>() }),
        )
        .collect()
}
