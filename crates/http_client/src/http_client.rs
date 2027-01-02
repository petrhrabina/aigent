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

/// Writes the body of the answer to `to`. A large file takes its time, so it may go on
/// for `limit`. It is asked for once: who calls it knows best when to try again.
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
    Ok(match user_agent {
        Some(name) => builder.user_agent(name),
        None => builder,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};

    use super::*;

    #[test]
    fn the_proxy_is_the_first_that_the_user_has_set() {
        let of = |variables: &[(&str, &str)]| {
            Proxy::of_user(|name| {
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
        let expected = Proxy {
            address: "http://one".into(),
            except: Some("here".into()),
        };
        assert_eq!(proxy, Some(expected));
    }

    /// A server that answers one request. Returns its address, and its thread gives the head of the
    /// request.
    fn server(
        status: &'static str,
        body: &'static str,
    ) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // To its end: what is left unread resets the connection when it closes.
            let mut head = String::new();
            let mut reader = BufReader::new(&stream);
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0, "{head}");
            }
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
            head
        });
        (url, thread)
    }

    #[test]
    fn a_download_writes_the_body_and_says_who_asks() {
        let (url, server) = server("200 OK", "the whole file");
        let mut file = Vec::new();
        download(&url, "Aigent-Test/1.0", None, LIMIT, &mut file).unwrap();
        assert_eq!(file, b"the whole file");
        let head = server.join().unwrap();
        let agent = head.lines().find_map(|line| {
            let (name, value) = line.split_once(": ")?;
            name.eq_ignore_ascii_case("user-agent").then_some(value)
        });
        assert_eq!(agent, Some("Aigent-Test/1.0"), "{head}");
    }

    #[test]
    fn a_page_that_says_not_found_is_not_taken_for_the_file() {
        let (url, server) = server("404 Not Found", "nothing is here");
        let mut file = Vec::new();
        let told = download(&url, "test", None, LIMIT, &mut file).unwrap_err();
        assert!(told.to_string().contains("404"), "{told}");
        assert_eq!(file, [] as [u8; 0]);
        server.join().unwrap();
    }

    #[test]
    fn a_download_fails_when_nobody_listens() {
        // The port was free a moment ago, and its listener is gone.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let mut file = Vec::new();
        download(&url, "test", None, LIMIT, &mut file).unwrap_err();
        assert_eq!(file, [] as [u8; 0]);
    }
}
