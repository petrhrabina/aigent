//! A release with one small grammar, on a server of the test. Nothing goes to the network.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, thread};

use process::Environment;
use sha2::{Digest, Sha256};

use crate::{Archive, Release};

/// The language of the grammar, which knows words, numbers, strings and comments.
pub const LANGUAGE: &str = "ron";

const HIGHLIGHTS: &str = r"; inherits: common
(number) @constant.numeric.integer
(word) @variable.other.member
";
const COMMON: &str = "(string) @string\n(comment) @comment\n";
/// The strings are in JSON.
const INJECTIONS: &str = r#"((comment) @injection.content
  (#set! injection.language "comment"))
((string) @injection.content
  (#set! injection.language "json"))
"#;

/// How the server answers.
#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Whole,
    /// The connection ends in the middle.
    CutOff,
    /// It is another archive than the one that was released.
    Other,
    /// Nobody listens, as without a network.
    Nobody,
}

/// The server, for as long as the process of the test runs.
pub struct Server {
    url: String,
    sha256: String,
    asked: Arc<AtomicUsize>,
}

impl Server {
    /// Starts a server that gives the archive, in the way of `answer`.
    ///
    /// # Panics
    ///
    /// Panics when the computer has no port for it.
    #[must_use]
    pub fn new(answer: Answer) -> Self {
        let archive = archive();
        let sha256 = format!("{:x}", Sha256::digest(&archive));
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("the port has a number");
        let asked = Arc::new(AtomicUsize::new(0));
        if answer != Answer::Nobody {
            let asked = asked.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    asked.fetch_add(1, Ordering::SeqCst);
                    serve(stream.expect("a connection"), answer, &archive);
                }
            });
        }
        Self {
            url: format!("http://{address}/grammars.tar.zst"),
            sha256,
            asked,
        }
    }

    #[must_use]
    pub fn release(&self) -> Release {
        Release {
            name: "test",
            archives: vec![Archive {
                url: self.url.clone(),
                sha256: self.sha256.clone(),
            }],
            user_agent: "Aigent/test".to_string(),
            environment: Environment::inherited(),
        }
    }

    /// How many times it was asked.
    #[must_use]
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

fn serve(mut stream: TcpStream, answer: Answer, archive: &[u8]) {
    // Closing with the request unread would reset the connection before the answer is read.
    let mut request = Vec::new();
    let mut byte = [0; 1];
    while !request.ends_with(b"\r\n\r\n")
        && stream.read(&mut byte).expect("a request") == 1
    {
        request.push(byte[0]);
    }
    let request = String::from_utf8(request).expect("a request in text");
    assert!(request.contains("user-agent: Aigent/test"), "{request}");
    let mut body = archive.to_vec();
    let length = body.len();
    match answer {
        Answer::CutOff => body.truncate(length / 2),
        Answer::Other => body[length / 2] ^= 1,
        Answer::Whole | Answer::Nobody => {}
    }
    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n");
    let sent = stream.write_all(&[head.as_bytes(), &body].concat());
    sent.expect("the answer is read");
}

/// The archive as the release has it, with the things that are not used too.
fn archive() -> Vec<u8> {
    let folder = tempfile::tempdir().expect("a folder");
    let library =
        format!("libtree-sitter-{LANGUAGE}{}", std::env::consts::DLL_SUFFIX);
    let built = folder.path().join(&library);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ron");
    let compiled = Environment::inherited()
        .command("cc")
        .args(["-shared", "-fPIC", "-I"])
        .arg(&source)
        .arg("-o")
        .arg(&built)
        .arg(source.join("parser.c"))
        .status()
        .expect("the compiler of C runs");
    assert!(compiled.success(), "the grammar was not compiled");

    let encoder = zstd::stream::write::Encoder::new(Vec::new(), 1);
    let mut archive = tar::Builder::new(encoder.expect("an encoder"));
    let mut add = |path: &str, bytes: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        let added = archive.append_data(&mut header, path, bytes);
        added.expect("the archive takes a file");
    };
    let library_of_c = fs::read(&built).expect("the library");
    add(&library, &library_of_c);
    add(
        &format!("{library}.dSYM/Contents/Resources/DWARF/{library}"),
        b"symbols",
    );
    add("ron/highlights.scm", HIGHLIGHTS.as_bytes());
    add("ron/injections.scm", INJECTIONS.as_bytes());
    add("ron/indents.scm", b"");
    add("common/highlights.scm", COMMON.as_bytes());
    let encoder = archive.into_inner().expect("the archive");
    encoder.finish().expect("the archive is compressed")
}
