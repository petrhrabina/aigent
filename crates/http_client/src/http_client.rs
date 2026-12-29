use std::io::{Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use reqwest::{
    Method,
    header::{HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};

static OFFLINE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Makes every request Lapce makes in this process fail without connecting.
pub fn set_offline() {
    OFFLINE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Every request Lapce makes goes through here.
/// The error of a network request that was not made because Lapce runs offline.
#[derive(Debug)]
pub struct Offline;

impl std::fmt::Display for Offline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Aigent runs offline and makes no network requests")
    }
}

impl std::error::Error for Offline {}

/// Logs why a network request failed, at the level its cause has. A request not made
/// because Lapce runs offline is what the user asked for: DEBUG. Any other failure is of the
/// network or the server, outside Lapce, and the caller tells the user: WARN.
pub fn log_network_error(err: &anyhow::Error) {
    if err.is::<Offline>() {
        tracing::debug!("a network request was not made: {err:?}");
    } else {
        tracing::warn!("a network request failed: {err:?}");
    }
}

pub fn get_url<T: reqwest::IntoUrl + Clone>(
    url: T,
    user_agent: Option<&str>,
) -> Result<reqwest::blocking::Response> {
    fetch(
        OFFLINE.load(std::sync::atomic::Ordering::Relaxed),
        url,
        user_agent,
    )
}

/// Writes the body of the answer to `to`. A large file takes its time, so unlike [`get_url`] it may
/// go on for `limit`. It is asked for once: who calls it knows best when to try again.
pub fn download(
    url: &str,
    user_agent: &str,
    limit: Duration,
    to: &mut impl Write,
) -> Result<()> {
    if OFFLINE.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(anyhow!(Offline));
    }
    let client = client(Some(user_agent), limit)?;
    let mut answer = client.get(url).send()?.error_for_status()?;
    answer.copy_to(to)?;
    Ok(())
}

/// A request that the user has put together, such as a step of a workflow.
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub user_agent: &'a str,
    /// Their values are in no error and in no log.
    pub headers: &'a [(String, String)],
    pub body: Option<String>,
    /// Refuses to be sent on to another server, which would get the headers too.
    pub stays_on_server: bool,
    /// For all of it, with the body of the answer.
    pub limit: Duration,
    /// The most bytes that the body of the answer may have.
    pub size: usize,
}

/// The answer to a [`Request`], whatever its status is.
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends the request once: it can change something on the server.
pub fn send(request: &Request) -> Result<Answer> {
    if OFFLINE.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(anyhow!(Offline));
    }
    let end = Instant::now() + request.limit;
    let mut headers = HeaderMap::new();
    for (name, value) in request.headers {
        let known = HeaderName::from_bytes(name.as_bytes())
            .with_context(|| format!("{name:?} is no name of a header"))?;
        let mut value = HeaderValue::from_str(value)
            .with_context(|| format!("the header {name} cannot have its value"))?;
        value.set_sensitive(true);
        headers.append(known, value);
    }
    let method = Method::from_bytes(request.method.as_bytes())?;
    let stays = request.stays_on_server;
    let policy = Policy::custom(move |attempt| {
        let from = attempt.previous().last().map(|it| it.origin());
        if stays && from != Some(attempt.url().origin()) {
            attempt.error("the server sends the request on to another one")
        } else if attempt.previous().len() > REDIRECTS {
            attempt.error("the server sends the request on and on")
        } else {
            attempt.follow()
        }
    });
    let client = builder(Some(request.user_agent), request.limit)?
        .redirect(policy)
        .build()?;
    let mut asked = client.request(method, request.url).headers(headers);
    if let Some(body) = &request.body {
        asked = asked.body(body.clone());
    }
    let mut answer = asked.send().map_err(reqwest::Error::without_url)?;

    let status = answer.status().as_u16();
    let mut body = Vec::new();
    let mut piece = [0; 16 * 1024];
    loop {
        let count = answer
            .read(&mut piece)
            .context("the answer has not come whole")?;
        if count == 0 {
            return Ok(Answer { status, body });
        }
        body.extend_from_slice(&piece[..count]);
        if body.len() > request.size {
            return Err(anyhow!("the answer is larger than {} bytes", request.size));
        }
        // The limit of the client is for each piece.
        if Instant::now() > end {
            return Err(anyhow!(
                "the answer has not come in {} s",
                request.limit.as_secs()
            ));
        }
    }
}

/// How many times a request may be sent on.
const REDIRECTS: usize = 10;

/// How long a connection and a small answer may take.
const LIMIT: Duration = Duration::from_secs(10);

fn client(
    user_agent: Option<&str>,
    limit: Duration,
) -> Result<reqwest::blocking::Client> {
    Ok(builder(user_agent, limit)?.build()?)
}

fn builder(
    user_agent: Option<&str>,
    limit: Duration,
) -> Result<reqwest::blocking::ClientBuilder> {
    let proxy = match std::env::var("https_proxy") {
        Ok(proxy) => Some(proxy),
        // Most run without a proxy.
        Err(std::env::VarError::NotPresent) => None,
        Err(err) => {
            tracing::warn!(
                "the proxy in the variable https_proxy is not used: {err:#}"
            );
            None
        }
    };
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(LIMIT)
        .timeout(limit);
    if let Some(proxy) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    if let Some(user_agent) = user_agent {
        builder = builder.user_agent(user_agent);
    }
    Ok(builder)
}

fn fetch<T: reqwest::IntoUrl + Clone>(
    offline: bool,
    url: T,
    user_agent: Option<&str>,
) -> Result<reqwest::blocking::Response> {
    if offline {
        return Err(anyhow!(Offline));
    }
    let client = client(user_agent, LIMIT)?;
    let mut try_time = 0;
    loop {
        let rs = client.get(url.clone()).send();
        match rs {
            // The error of the last try is the one the caller is given.
            Err(err) if try_time <= 3 => {
                tracing::debug!(
                    "a network request failed and is made again (try {}): {err:#}",
                    try_time + 1
                );
                try_time += 1;
            }
            rs => return Ok(rs?),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    /// A listener on loopback that answers each connection with an empty 200, and the URL to
    /// reach it.
    fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        (listener, url)
    }

    /// Whether a connection is waiting on `listener`, answering it if so.
    fn connected(listener: &TcpListener) -> bool {
        listener.set_nonblocking(true).unwrap();
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
                true
            }
            Err(_) => false,
        }
    }

    #[test]
    fn offline_a_request_fails_without_connecting() {
        let (listener, url) = listener();
        let result = super::fetch(true, url.as_str(), None);
        let reached = connected(&listener);
        assert_eq!(
            (result.is_err(), reached),
            (true, false),
            "offline: (the request failed, the listener got a connection)"
        );
    }

    #[test]
    fn online_a_request_reaches_the_listener() {
        let (listener, url) = listener();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Closing with the request unread resets the connection before the client reads the
            // reply, and the client's retry then finds the listener gone.
            let mut request = Vec::new();
            let mut byte = [0; 1];
            while !request.ends_with(b"\r\n\r\n")
                && stream.read(&mut byte).unwrap() == 1
            {
                request.push(byte[0]);
            }
            let _ =
                stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        });
        let result = super::fetch(false, url.as_str(), None);
        server.join().unwrap();
        assert!(result.is_ok(), "online: {result:?}");
    }
}
