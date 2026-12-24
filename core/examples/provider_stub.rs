use std::borrow::Cow;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use anyhow::Context;
use serde::{Deserialize, Serialize};

const MODELS: [&str; 2] = ["stub-1", "stub-2"];
const CHUNK_ID: &str = "chatcmpl-stub";
const CHUNK_OBJECT: &str = "chat.completion.chunk";
const REFUSED: &[u8] = b"refuse this turn";

struct Request {
    line: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

impl Request {
    fn target(&self) -> (&str, &str) {
        let mut parts = self.line.split_whitespace();
        (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Auth {
    Missing,
    Accepted,
    Other,
}

impl fmt::Display for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "no key",
            Self::Accepted => "key ok",
            Self::Other => "other key",
        })
    }
}

#[derive(Serialize)]
struct ModelEntry {
    id: &'static str,
    object: &'static str,
    owned_by: &'static str,
    context_length: u32,
}

#[derive(Serialize)]
struct ModelList {
    object: &'static str,
    data: [ModelEntry; 2],
}

#[derive(Deserialize)]
struct ChatRequest<'a> {
    #[serde(borrow)]
    model: Cow<'a, str>,
}

#[derive(Serialize)]
struct Delta<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
}

#[derive(Serialize)]
struct Choice<'a> {
    index: u32,
    delta: Delta<'a>,
    finish_reason: Option<&'static str>,
}

#[derive(Serialize)]
#[expect(clippy::struct_field_names, reason = "the OpenAI usage object names its fields so")]
struct Usage {
    prompt_tokens: u32,
    completion_tokens: u32,
    total_tokens: u32,
}

#[derive(Serialize)]
struct Chunk<'a> {
    id: &'static str,
    object: &'static str,
    model: &'a str,
    choices: [Choice<'a>; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<Usage>,
}

fn read_request(stream: &TcpStream) -> anyhow::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut length = 0_usize;
    let mut authorization = None;
    let mut header = String::new();
    loop {
        header.clear();
        reader.read_line(&mut header)?;
        if header.trim().is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().with_context(|| format!("content-length {value}"))?;
        } else if name.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.to_owned());
        }
    }
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body)?;
    Ok(Request { line, authorization, body })
}

fn respond(mut stream: &TcpStream, status: &str, content_type: &str, body: &[u8]) -> anyhow::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn serve(stream: &TcpStream, key: &str) -> anyhow::Result<()> {
    let request = read_request(stream)?;
    let auth = match request.authorization.as_deref() {
        None => Auth::Missing,
        Some(value) if value.strip_prefix("Bearer ") == Some(key) => Auth::Accepted,
        Some(_) => Auth::Other,
    };
    let (method, path) = request.target();
    eprintln!("provider_stub: {method} {path} ({auth})");
    match (method, path) {
        ("GET", "/v1/models") => {
            if auth == Auth::Other {
                return respond(stream, "401 Unauthorized", "application/json", br#"{"error":{"message":"bad key"}}"#);
            }
            let list = ModelList {
                object: "list",
                data: MODELS.map(|id| ModelEntry { id, object: "model", owned_by: "stub", context_length: 32768 }),
            };
            respond(stream, "200 OK", "application/json", &serde_json::to_vec(&list)?)
        }
        ("POST", "/v1/chat/completions") if request.body.windows(REFUSED.len()).any(|part| part == REFUSED) => {
            respond(stream, "400 Bad Request", "application/json", br#"{"error":{"message":"refused as asked"}}"#)
        }
        ("POST", "/v1/chat/completions") => {
            let model = serde_json::from_slice::<ChatRequest<'_>>(&request.body)
                .map_or(Cow::Borrowed("unknown"), |chat| chat.model);
            let text = format!("Stub reply from {model} ({auth}).");
            let pieces = text.split_inclusive(' ').enumerate().map(|(index, piece)| {
                let role = (index == 0).then_some("assistant");
                let choice = Choice { index: 0, delta: Delta { role, content: Some(piece) }, finish_reason: None };
                (choice, None::<Usage>)
            });
            let last = Choice { index: 0, delta: Delta { role: None, content: None }, finish_reason: Some("stop") };
            let totals = Usage { prompt_tokens: 12, completion_tokens: 6, total_tokens: 18 };
            let mut stream_body = Vec::new();
            for (choice, usage) in pieces.chain([(last, Some(totals))]) {
                stream_body.extend_from_slice(b"data: ");
                serde_json::to_writer(
                    &mut stream_body,
                    &Chunk { id: CHUNK_ID, object: CHUNK_OBJECT, model: &model, choices: [choice], usage },
                )?;
                stream_body.extend_from_slice(b"\n\n");
            }
            stream_body.extend_from_slice(b"data: [DONE]\n\n");
            respond(stream, "200 OK", "text/event-stream", &stream_body)
        }
        _ => respond(stream, "404 Not Found", "application/json", br#"{"error":{"message":"not found"}}"#),
    }
}

fn main() -> anyhow::Result<()> {
    let key: Arc<str> = std::env::args().nth(1).context("usage: provider_stub <expected key>")?.into();
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    println!("{}", listener.local_addr()?.port());
    std::io::stdout().flush()?;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let key = Arc::clone(&key);
        std::thread::spawn(move || {
            if let Err(error) = serve(&stream, &key) {
                eprintln!("provider_stub: {error:#}");
            }
        });
    }
    Ok(())
}
