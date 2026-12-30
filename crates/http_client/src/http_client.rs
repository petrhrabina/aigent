use std::io::{Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use reqwest::{
    Method,
    header::{HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};

/// The server through which all requests of the user go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    address: String,
    /// The servers that are asked without it, in the words of the variable `no_proxy`.
    except: Option<String>,
}

impl Proxy {
    /// The one in the environment of the user, whose variables `variable` gives. Most have none.
    #[must_use]
    pub fn of_user(variable: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let first = |names: [&str; 4]| {
            let mut values = names.into_iter().filter_map(&variable);
            values.find(|it| !it.is_empty())
        };
        let address =
            first(["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"])?;
        let except = ["no_proxy", "NO_PROXY"].into_iter().find_map(&variable);
        Some(Self { address, except })
    }
}

/// Asks for the address, more times when there is no answer.
///
/// # Errors
///
/// Fails when the client cannot be made or none of the five tries has an answer.
pub fn get_url(
    url: &str,
    user_agent: Option<&str>,
    proxy: Option<&Proxy>,
) -> Result<reqwest::blocking::Response> {
    let client = client(user_agent, proxy, LIMIT)?;
    let mut try_time = 0;
    loop {
        let rs = client.get(url).send();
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

/// Writes the body of the answer to `to`. A large file takes its time, so unlike [`get_url`] it may
/// go on for `limit`. It is asked for once: who calls it knows best when to try again.
///
/// # Errors
///
/// Fails when there is no answer, when it is not a success, and when `to` cannot be written.
pub fn download(
    url: &str,
    user_agent: &str,
    proxy: Option<&Proxy>,
    limit: Duration,
    to: &mut impl Write,
) -> Result<()> {
    let client = client(Some(user_agent), proxy, limit)?;
    let mut answer = client.get(url).send()?.error_for_status()?;
    answer.copy_to(to)?;
    Ok(())
}

/// A request that the user has put together, such as a step of a workflow.
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub user_agent: &'a str,
    pub proxy: Option<&'a Proxy>,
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
///
/// # Errors
///
/// Fails when a header or the method is not a valid one, when there is no whole answer, and when it
/// is too large or comes from elsewhere than allowed. A status that is not a success is an
/// [`Answer`] too.
pub fn send(request: &Request) -> Result<Answer> {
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
        let from = attempt.previous().last().map(reqwest::Url::origin);
        if stays && from != Some(attempt.url().origin()) {
            attempt.error("the server sends the request on to another one")
        } else if attempt.previous().len() > REDIRECTS {
            attempt.error("the server sends the request on and on")
        } else {
            attempt.follow()
        }
    });
    let client = builder(Some(request.user_agent), request.proxy, request.limit)?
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
    proxy: Option<&Proxy>,
    limit: Duration,
) -> Result<reqwest::blocking::Client> {
    Ok(builder(user_agent, proxy, limit)?.build()?)
}

fn builder(
    user_agent: Option<&str>,
    proxy: Option<&Proxy>,
    limit: Duration,
) -> Result<reqwest::blocking::ClientBuilder> {
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(LIMIT)
        .timeout(limit);
    if let Some(proxy) = proxy {
        let except = proxy.except.as_deref();
        let except = except.and_then(reqwest::NoProxy::from_string);
        let proxy = reqwest::Proxy::all(&proxy.address)?.no_proxy(except);
        builder = builder.proxy(proxy);
    }
    if let Some(user_agent) = user_agent {
        builder = builder.user_agent(user_agent);
    }
    Ok(builder)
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

    #[test]
    fn the_proxy_is_the_first_that_the_user_has_set() {
        let of = |variables: &[(&str, &str)]| {
            super::Proxy::of_user(|name| {
                let found = variables.iter().find(|(it, _)| *it == name)?;
                Some(found.1.to_string())
            })
        };
        assert_eq!(of(&[("https_proxy", ""), ("no_proxy", "here")]), None);
        let proxy = of(&[
            ("ALL_PROXY", "http://all"),
            ("HTTPS_PROXY", "http://one"),
            ("NO_PROXY", "here"),
        ]);
        let expected = super::Proxy {
            address: "http://one".into(),
            except: Some("here".into()),
        };
        assert_eq!(proxy, Some(expected));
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
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the client may hang up first, the test reads what the client got"
            )]
            let _ =
                stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        });
        let result = super::get_url(&url, None, None);
        server.join().unwrap();
        assert!(result.is_ok(), "online: {result:?}");
    }
}
