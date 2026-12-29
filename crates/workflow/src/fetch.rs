//! The brick `fetch`: asks a server and makes the output from parts of its answer.

use std::{
    cell::LazyCell,
    collections::{BTreeMap, BTreeSet},
    sync::{LazyLock, mpsc},
    thread,
    time::Duration,
};

use domain::BrickInfo;
use http_client::{Answer, Request};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use serde_json_path::JsonPath;
use url::{Host, Url};

use crate::{
    brick::{Brick, Plan, Work, Wrong},
    shape::Shape,
};

/// Gives the value of a variable of the environment, `None` when it is not set.
pub(crate) type Variables = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub(crate) struct Fetch {
    pub(crate) variables: Variables,
}

const USER_AGENT: &str = "Aigent";
const TYPE: &str = "content-type";

/// In place of a secret that the server has sent back.
const HIDDEN: &str = "•••";

/// A header whose name has any of these is a secret.
const SECRET_NAMES: [&str; 8] = [
    "api-key",
    "apikey",
    "auth",
    "cookie",
    "password",
    "private-key",
    "secret",
    "token",
];

/// What can be in a part of a path or of a query as it is.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// `{{name}}` is the property of the input.
static PLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{\s*([^{}]+?)\s*\}\}").expect("the pattern is right")
});

#[derive(Deserialize)]
struct Settings {
    url: String,
    #[serde(default = "get")]
    method: String,
    #[serde(default)]
    headers: BTreeMap<String, Header>,
    body: Option<Value>,
    #[serde(default = "seconds")]
    seconds: u64,
    #[serde(default = "max_bytes")]
    max_bytes: usize,
    pick: Option<BTreeMap<String, Pick>>,
}

fn get() -> String {
    "GET".to_string()
}

fn seconds() -> u64 {
    30
}

fn max_bytes() -> usize {
    1024 * 1024
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Header {
    Plain(String),
    /// The value is in the environment, and nowhere else.
    Variable {
        variable: String,
        #[serde(default)]
        prefix: String,
    },
}

#[derive(Deserialize)]
struct Pick {
    path: Option<String>,
    regex: Option<String>,
    #[serde(default)]
    all: bool,
}

impl Brick for Fetch {
    fn info(&self) -> BrickInfo {
        BrickInfo {
            name: "fetch".to_string(),
            description: "Asks a server and takes parts of its answer".to_string(),
            is_paid: false,
            settings: json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "minLength": 1,
                        "description": "{{name}} is a property of the input"
                    },
                    "method": {
                        "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"],
                        "default": get()
                    },
                    "headers": {
                        "type": "object",
                        "description": "A secret is in a variable of the environment",
                        "additionalProperties": {
                            "anyOf": [
                                { "type": "string" },
                                {
                                    "type": "object",
                                    "properties": {
                                        "variable": { "type": "string", "minLength": 1 },
                                        "prefix": { "type": "string" }
                                    },
                                    "required": ["variable"],
                                    "additionalProperties": false
                                }
                            ]
                        }
                    },
                    "body": {
                        "description": "Any JSON, {{name}} in its texts is a property of the input"
                    },
                    "seconds": {
                        "type": "integer", "minimum": 1, "maximum": 300, "default": seconds()
                    },
                    "max_bytes": {
                        "type": "integer", "minimum": 1, "maximum": 20 * 1024 * 1024,
                        "default": max_bytes()
                    },
                    "pick": {
                        "type": "object",
                        "description": "Properties of the output and where they are in the answer. \
                                        Without it the whole answer is the output",
                        "additionalProperties": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "JSONPath, $.author.name" },
                                "regex": {
                                    "type": "string",
                                    "description": "Its first group, or all of it"
                                },
                                "all": {
                                    "type": "boolean", "default": false,
                                    "description": "A list of all that is found, not only the first"
                                }
                            },
                            "oneOf": [{ "required": ["path"] }, { "required": ["regex"] }],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["url"],
                "additionalProperties": false
            }),
        }
    }

    fn check(&self, plan: &Plan) -> Vec<Wrong> {
        let settings: Settings = match read(plan.settings) {
            Ok(settings) => settings,
            Err(reason) => return vec![(String::new(), reason)],
        };
        let mut wrong = Vec::new();
        if let Err(reason) = address(&settings.url) {
            wrong.push(("url".to_string(), reason));
        }
        let mut names = names_in(&settings.url, "url");
        if let Some(body) = &settings.body {
            names_in_json(body, "body", &mut names);
        }
        for (place, name) in names {
            let reason = match plan.input {
                Some(input) if input.requires(&name) => continue,
                Some(input) if input.has(&name) => {
                    format!("{name} can be missing in {}", input.name)
                }
                Some(input) => format!("{name} is not in {}", input.name),
                None => format!("the step has no input to take {name} from"),
            };
            wrong.push((place, reason));
        }
        for (name, header) in &settings.headers {
            let small = name.to_ascii_lowercase();
            let is_secret = SECRET_NAMES.iter().any(|it| small.contains(it));
            if is_secret && matches!(header, Header::Plain(_)) {
                wrong.push((
                    format!("headers/{name}"),
                    "it is a secret, so name a variable of the environment that has it: \
                     { \"variable\": \"NAME\" }"
                        .to_string(),
                ));
            }
        }
        let Some(picks) = &settings.pick else {
            return wrong;
        };
        for (name, pick) in picks {
            let place = format!("pick/{name}");
            if !plan.output.has(name) {
                let reason = format!("{name} is not in {}", plan.output.name);
                wrong.push((place.clone(), reason));
            }
            if let Err(reason) = Finder::new(pick) {
                wrong.push((place, reason));
            }
        }
        for name in plan.output.required().filter(|it| !picks.contains_key(*it)) {
            let reason = format!("{} requires {name}", plan.output.name);
            wrong.push(("pick".to_string(), reason));
        }
        wrong
    }

    fn run(&self, plan: &Plan, work: &Work) -> Result<Value, String> {
        let settings: Settings = read(plan.settings)?;
        let (mut headers, secrets) = self.headers(&settings.headers)?;
        address(&settings.url)?;
        let url = filled(&settings.url, |name| {
            let text = text_of(work.input.as_ref(), name)?;
            // They would lead to another place of the server.
            if text == "." || text == ".." {
                return Err(format!("{name} cannot be {text}"));
            }
            Ok(utf8_percent_encode(&text, PLAIN).to_string())
        })?;
        if !secrets.is_empty() && !is_private(&url) {
            return Err("A secret can be sent only by https".to_string());
        }
        let body = settings.body.as_ref();
        let body = body
            .map(|it| filled_json(it, work.input.as_ref()))
            .transpose()?;
        let has_type = |it: &(String, String)| it.0.eq_ignore_ascii_case(TYPE);
        if body.is_some() && !headers.iter().any(has_type) {
            headers.push((TYPE.to_string(), "application/json".to_string()));
        }

        let has_secrets = !secrets.is_empty();
        let (method, limit) =
            (settings.method, Duration::from_secs(settings.seconds));
        let size = settings.max_bytes;
        let (sender, heard) = mpsc::channel();
        work.stop.on_stop({
            let sender = sender.clone();
            // Nobody listens once the step has ended.
            move || drop(sender.send(None))
        });
        // A stop does not wait for the server. The thread ends by the limit of the request, which can
        // be reached by the connection and by the answer.
        let asking = thread::Builder::new().name("fetch".into()).spawn(move || {
            let answer = http_client::send(&Request {
                method: &method,
                url: &url,
                user_agent: USER_AGENT,
                stays_on_server: has_secrets,
                headers: &headers,
                body: body.map(|it| it.to_string()),
                limit,
                size,
            });
            drop(sender.send(Some(answer)));
        });
        asking.map_err(|error| format!("The request was not sent: {error}"))?;
        let answer = match heard.recv_timeout(limit * 3) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Err("It was stopped".to_string()),
            Err(_) => return Err("The request has ended without an answer".into()),
        };
        let Answer { status, body } =
            answer.map_err(|error| format!("The request has failed: {error:#}"))?;

        let mut text = String::from_utf8_lossy(&body).into_owned();
        for secret in secrets {
            text = text.replace(&secret, HIDDEN);
        }
        *work.content.lock() = Some(text.clone());
        if !(200..300).contains(&status) {
            return Err(format!("The server answered with the status {status}"));
        }
        picked(settings.pick.as_ref(), &text, plan.output)
    }
}

fn read(settings: &Value) -> Result<Settings, String> {
    Settings::deserialize(settings).map_err(|error| error.to_string())
}

impl Fetch {
    /// The headers as they are sent, and the secrets in them.
    fn headers(
        &self,
        headers: &BTreeMap<String, Header>,
    ) -> Result<(Vec<(String, String)>, Vec<String>), String> {
        let (mut sent, mut secrets) = (Vec::new(), Vec::new());
        for (name, header) in headers {
            let value = match header {
                Header::Plain(value) => value.clone(),
                Header::Variable { variable, prefix } => {
                    let value = (self.variables)(variable);
                    let value = value.filter(|it| !it.is_empty()).ok_or_else(|| {
                        format!(
                            "The variable {variable} for the header {name} is not set"
                        )
                    })?;
                    secrets.push(value.clone());
                    format!("{prefix}{value}")
                }
            };
            sent.push((name.clone(), value));
        }
        Ok((sent, secrets))
    }
}

/// Checks that the server is known before the input is. The input can come from another server, and
/// that one must not say where the request, and the secrets in it, go.
fn address(url: &str) -> Result<(), String> {
    let with = |value: &str| {
        let url = filled(url, |_| Ok(value.to_string()))?;
        Url::parse(&url).map_err(|error| error.to_string())
    };
    let (one, other) = (with("1")?, with("2")?);
    if !matches!(one.scheme(), "http" | "https") {
        return Err("only http and https can be fetched".to_string());
    }
    if one.origin() != other.origin() {
        return Err("the server cannot come from the input".to_string());
    }
    if !one.username().is_empty() || one.password().is_some() {
        return Err(
            "a password cannot be in the URL, use a header with a variable".into(),
        );
    }
    Ok(())
}

/// Whether nobody on the way can read the request.
fn is_private(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            || match url.host() {
                Some(Host::Domain(name)) => name == "localhost",
                Some(Host::Ipv4(address)) => address.is_loopback(),
                Some(Host::Ipv6(address)) => address.is_loopback(),
                None => false,
            }
    })
}

fn names_in(text: &str, place: &str) -> Vec<(String, String)> {
    PLACE
        .captures_iter(text)
        .map(|it| (place.to_string(), it[1].to_string()))
        .collect()
}

fn names_in_json(value: &Value, place: &str, names: &mut Vec<(String, String)>) {
    match value {
        Value::String(text) => names.extend(names_in(text, place)),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                names_in_json(item, &format!("{place}/{index}"), names);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                names_in_json(field, &format!("{place}/{name}"), names);
            }
        }
        _ => {}
    }
}

/// `text` with the values in place of the names.
fn filled(
    text: &str,
    value: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut problem = None;
    let filled = PLACE.replace_all(text, |found: &Captures| {
        value(&found[1]).unwrap_or_else(|reason| {
            problem.get_or_insert(reason);
            String::new()
        })
    });
    let filled = filled.into_owned();
    match problem {
        Some(reason) => Err(reason),
        None => Ok(filled),
    }
}

/// A text that is only a name becomes the value itself, also a number or a list.
fn filled_json(value: &Value, input: Option<&Value>) -> Result<Value, String> {
    Ok(match value {
        Value::String(text) => {
            let whole = PLACE
                .captures(text)
                .filter(|it| it[0].len() == text.trim().len());
            match whole {
                Some(found) => property(input, &found[1])?.clone(),
                None => filled(text, |name| text_of(input, name))?.into(),
            }
        }
        Value::Array(items) => {
            let items = items.iter().map(|it| filled_json(it, input));
            items.collect::<Result<_, _>>()?
        }
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(name, it)| Ok((name.clone(), filled_json(it, input)?)));
            Value::Object(fields.collect::<Result<_, String>>()?)
        }
        other => other.clone(),
    })
}

fn property<'a>(input: Option<&'a Value>, name: &str) -> Result<&'a Value, String> {
    let value = input.and_then(|it| it.get(name));
    value.ok_or_else(|| format!("{name} is not in the input"))
}

fn text_of(input: Option<&Value>, name: &str) -> Result<String, String> {
    match property(input, name)? {
        Value::String(text) => Ok(text.clone()),
        value @ (Value::Number(_) | Value::Bool(_)) => Ok(value.to_string()),
        _ => Err(format!("{name} is not a text, a number, or yes and no")),
    }
}

enum Finder {
    Path(JsonPath),
    Regex(Regex),
}

impl Finder {
    fn new(pick: &Pick) -> Result<Self, String> {
        match (&pick.path, &pick.regex) {
            (Some(path), None) => JsonPath::parse(path)
                .map(Self::Path)
                .map_err(|error| format!("the path cannot be read: {error}")),
            (None, Some(regex)) => Regex::new(regex)
                .map(Self::Regex)
                .map_err(|error| error.to_string()),
            _ => Err("it needs a path or a regex, one of them".to_string()),
        }
    }
}

fn picked(
    picks: Option<&BTreeMap<String, Pick>>,
    text: &str,
    output: &Shape,
) -> Result<Value, String> {
    // Read only when somebody wants it: a page in HTML is none.
    let document = LazyCell::new(|| json_of(text));
    let Some(picks) = picks else {
        return document.clone();
    };
    let mut fields = Map::new();
    for (name, pick) in picks {
        let types = output.types(name, pick.all);
        let mut found = match Finder::new(pick)? {
            Finder::Path(path) => {
                let document = document.as_ref().map_err(Clone::clone)?;
                path.query(document).all().into_iter().cloned().collect()
            }
            Finder::Regex(regex) => regex
                .captures_iter(text)
                .filter_map(|it| it.get(1).or_else(|| it.get(0)))
                .map(|it| typed(it.as_str(), &types))
                .collect::<Vec<_>>(),
        };
        if pick.all {
            fields.insert(name.clone(), Value::Array(found));
        } else if !found.is_empty() {
            fields.insert(name.clone(), found.swap_remove(0));
        }
    }
    Ok(Value::Object(fields))
}

fn json_of(text: &str) -> Result<Value, String> {
    // The place only, the error could have a piece of the answer.
    serde_json::from_str(text).map_err(|error| {
        format!(
            "The answer is not JSON (line {}, column {}), its parts can be taken only by a regex",
            error.line(),
            error.column()
        )
    })
}

/// A text found by a regex as the type that is wanted. When it is none of it, the check of the output
/// tells.
fn typed(text: &str, types: &BTreeSet<String>) -> Value {
    let is_text = types.is_empty() || types.contains("string");
    let read = (!is_text).then(|| serde_json::from_str(text.trim()));
    match read {
        Some(Ok(value)) => value,
        Some(Err(_)) | None => text.into(),
    }
}
