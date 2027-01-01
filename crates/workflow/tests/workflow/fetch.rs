//! Steps that ask a server.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use workflow::{Engine as _, Error, State};

use crate::support::{
    SECRET, World, end_of, shape, start_with, states, text, texts, whole,
};

/// Answers by the path of the request, and remembers whole requests.
struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// `answer` gets the whole request and returns the status, a header and the body.
    fn start(
        answer: impl Fn(&str) -> (u16, String, String) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut reader = BufReader::new(stream.unwrap());
                let (mut request, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let small = line.to_lowercase();
                    if let Some(count) = small.strip_prefix("content-length:") {
                        length = count.trim().parse().unwrap();
                    }
                    request += &line;
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                request += &String::from_utf8(body).unwrap();
                seen.lock().unwrap().push(request.clone());
                let (status, header, body) = answer(&request);
                let head = format!(
                    "HTTP/1.1 {status} Status\r\n{header}content-length: {}\r\n\
                     connection: close\r\n\r\n",
                    body.len()
                );
                let mut stream = reader.into_inner();
                let sent = stream
                    .write_all(head.as_bytes())
                    .and_then(|()| stream.write_all(body.as_bytes()));
                if let Err(error) = sent {
                    // Who asked does not read an answer that is too large.
                    println!("the answer was not sent: {error}");
                }
            }
        });
        Self { url, requests }
    }

    fn with(body: &str) -> Self {
        let body = body.to_string();
        Self::start(move |_| (200, String::new(), body.clone()))
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn world() -> World {
    World::new(&[
        ("id", shape(&[("id", text())])),
        (
            "ticket",
            shape(&[("title", text()), ("labels", texts()), ("votes", whole())]),
        ),
        (
            "any",
            json!({ "type": "object", "properties": { "a": {} } }),
        ),
    ])
}

fn fetch(settings: &Value, output: &str) -> Value {
    json!({ "id": "fetch", "brick": "fetch", "output": output, "settings": settings })
}

const TICKET: &str = r#"{ "title": "Crash", "author": { "name": "me" },
    "labels": [{ "name": "bug" }, { "name": "ui" }], "text": "It has 42 votes" }"#;

fn picks() -> Value {
    json!({
        "title": { "path": "$.title" },
        "labels": { "path": "$.labels[*].name", "all": true },
        "votes": { "regex": r"has (\d+) votes" }
    })
}

#[test]
fn chosen_parts_of_the_answer_are_the_output() {
    let world = world();
    let engine = world.open();
    let server = Server::with(TICKET);
    let mut step = fetch(
        &json!({ "url": format!("{}/tickets/{{{{id}}}}?q={{{{ id }}}}", server.url),
            "method": "POST", "headers": { "X-Kind": "test" },
            "body": { "id": "{{id}}", "text": "of {{id}}" }, "pick": picks() }),
        "ticket",
    );
    step["from"] = json!(["run"]);
    step["input"] = json!("id");
    let definition = json!({ "name": "Test", "input": "id", "steps": [step] });
    let workflow = world.save(&engine, &definition);
    let input = Some(json!({ "id": "a/../b?c=1&d" }));
    let run = start_with(&engine, &workflow, input).unwrap();
    let row = end_of(&engine, &run);
    let expected = json!({ "title": "Crash", "labels": ["bug", "ui"], "votes": 42 });
    assert_eq!(row.steps[0].output, Some(expected), "{row:?}");
    assert_eq!((row.state, row.cost_usd()), (State::Done, 0.0));

    let request = server.requests().remove(0);
    // The value stays one part of the path and of the query.
    let value = "a%2F..%2Fb%3Fc%3D1%26d";
    let line = format!("POST /tickets/{value}?q={value} HTTP/1.1");
    assert!(request.starts_with(&line), "{request}");
    let small = request.to_lowercase();
    assert!(small.contains("x-kind: test"), "{request}");
    assert!(
        small.contains("content-type: application/json"),
        "{request}"
    );
    let sent = r#"{"id":"a/../b?c=1&d","text":"of a/../b?c=1&d"}"#;
    assert!(request.ends_with(sent), "{request}");

    let input = Some(json!({ "id": ".." }));
    let run = start_with(&engine, &workflow, input).unwrap();
    let error = end_of(&engine, &run).steps[0].error.clone().unwrap();
    assert_eq!(error, "id cannot be ..");
}

#[test]
fn an_answer_that_is_of_no_use_says_why() {
    let world = world();
    let engine = world.open();
    let server = Server::start(|request| {
        let path = request.split(' ').nth(1).unwrap();
        match path {
            "/gone" => (404, String::new(), "walrus".to_string()),
            "/large" => (200, String::new(), "walrus".repeat(1000)),
            "/slow" => {
                thread::sleep(Duration::from_secs(4));
                (200, String::new(), "{}".to_string())
            }
            "/loop" => (302, "location: /loop\r\n".to_string(), String::new()),
            "/text" => (200, String::new(), "walrus".to_string()),
            _ => (200, String::new(), TICKET.to_string()),
        }
    });
    for (path, settings, output, reason) in [
        ("/gone", json!({}), "any", "answered with the status 404"),
        (
            "/large",
            json!({ "max_bytes": 1000 }),
            "any",
            "larger than 1000 bytes",
        ),
        ("/loop", json!({}), "any", "The request has failed"),
        ("/text", json!({}), "any", "The answer is not JSON"),
        (
            "/fine",
            json!({}),
            "ticket",
            "does not fit the schema ticket: ",
        ),
        (
            "/slow",
            json!({ "seconds": 1 }),
            "any",
            "The request has failed",
        ),
    ] {
        let mut settings = settings;
        settings["url"] = json!(format!("{}{path}", server.url));
        let row = world.run(&engine, &json!([fetch(&settings, output)]));
        assert_eq!(row.state, State::Failed, "{path}");
        let error = row.steps[0].error.as_deref().unwrap();
        assert!(error.contains(reason), "{path}: {error}");
        assert!(!error.contains("walrus"), "{path}: {error}");
    }

    let nobody = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", nobody.local_addr().unwrap());
    drop(nobody);
    let row = world.run(&engine, &json!([fetch(&json!({ "url": url }), "any")]));
    let error = row.steps[0].error.as_deref().unwrap();
    assert!(error.contains("The request has failed"), "{error}");
}

/// The files under `folder` that have the text in them.
fn files_with(folder: &Path, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_with(&path, text));
        } else {
            let bytes = fs::read(&path).unwrap();
            if bytes.windows(text.len()).any(|it| it == text.as_bytes()) {
                found.push(path.display().to_string());
            }
        }
    }
    found
}

#[test]
fn a_secret_goes_to_its_server_and_to_no_file() {
    let world = world();
    let engine = world.open();
    // Sends back what it got.
    let server = Server::start(|request| {
        let body = json!({ "a": request }).to_string();
        (200, String::new(), body)
    });
    let headers =
        json!({ "Authorization": { "variable": "TOKEN", "prefix": "Bearer " } });
    let step = |url: &str| fetch(&json!({ "url": url, "headers": headers }), "any");
    let row = world.run(&engine, &json!([step(&server.url)]));
    assert_eq!(states(&row), [State::Done], "{row:?}");
    let sent = server.requests().remove(0);
    assert!(sent.contains(&format!("Bearer {SECRET}")), "{sent}");
    let output = row.steps[0].output.as_ref().unwrap()["a"].as_str().unwrap();
    assert!(output.contains("Bearer •••"), "{output}");
    assert_eq!(files_with(&world.root(), SECRET), [""; 0]);
    // The search itself works.
    assert_ne!(
        files_with(&world.root(), "Bearer"),
        [] as [std::string::String; 0]
    );

    // Another server does not get it.
    let other = Server::with("{}");
    let location = format!("location: {}/\r\n", other.url);
    let server = Server::start(move |_| (302, location.clone(), String::new()));
    let row = world.run(&engine, &json!([step(&server.url)]));
    assert_eq!(row.state, State::Failed);
    assert_eq!(other.requests(), [] as [std::string::String; 0]);
    // Without a secret there is nothing to keep.
    let plain = fetch(&json!({ "url": server.url }), "any");
    assert_eq!(world.run(&engine, &json!([plain])).state, State::Done);

    let row = world.run(&engine, &json!([step("http://example.com/")]));
    let error = row.steps[0].error.as_deref().unwrap();
    assert!(error.contains("only by https"), "{error}");
    let missing = json!({ "X": { "variable": "NOT_THERE" } });
    let missing = fetch(&json!({ "url": server.url, "headers": missing }), "any");
    let row = world.run(&engine, &json!([missing]));
    let error = row.steps[0].error.as_deref().unwrap();
    assert_eq!(error, "The variable NOT_THERE for the header X is not set");
}

#[test]
fn a_step_is_tried_before_it_is_right() {
    let world = world();
    let engine = world.open();
    let server = Server::with(TICKET);
    let trial = |settings: Value| {
        let step = fetch(&settings, "ticket");
        engine.try_step(&world.workspace, &step, None)
    };
    // At first only the address is known.
    let first = trial(json!({ "url": server.url })).unwrap();
    assert_eq!(first.content.as_deref(), Some(TICKET));
    assert!(first.error.unwrap().contains("votes"));
    let picked = json!({ "url": server.url, "pick": picks() });
    let right = trial(picked).unwrap();
    assert_eq!(right.error, None);
    assert_eq!(right.output.unwrap()["votes"], 42);
    let wrong = trial(json!({})).unwrap_err();
    assert!(matches!(wrong, Error::WrongStep(_)), "{wrong}");

    let agent = json!({ "id": "a", "brick": "agent", "output": "any",
        "settings": { "instructions": "echo", "model": "haiku" } });
    let paid = engine.try_step(&world.workspace, &agent, None);
    assert!(matches!(paid, Err(Error::Paid(_))));
    assert_eq!(*world.asked.lock().unwrap(), 0);
    assert_eq!(engine.runs(&world.workspace).unwrap().items, []);
}
