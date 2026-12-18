//! Window of Silver Sweep: a small web server that only listens on this computer.
//!
//! The server binds to `127.0.0.1`, checks the `Host` header and requires a
//! random token on every request, so other pages open in the browser cannot
//! talk to it. The program prints the address and tries to open it for you.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

const MAX_REQUEST: usize = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// One request from the page.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// HTTP method, for example `GET`.
    pub method: String,
    /// Path without the query string.
    pub path: String,
    /// Raw query string without the leading `?`.
    pub query: String,
    /// Request body as text.
    pub body: String,
}

impl Request {
    /// Value of a form or query field. The query string is searched before the body.
    pub fn param(&self, name: &str) -> Option<String> {
        query_value(&self.query, name).or_else(|| query_value(&self.body, name))
    }
}

/// What the server sends back.
#[derive(Debug, Clone)]
pub struct Response {
    /// HTTP status code.
    pub status: u16,
    /// Value of the `Content-Type` header.
    pub content_type: &'static str,
    /// Response body.
    pub body: Vec<u8>,
}

impl Response {
    /// A page.
    pub fn html(page: impl Into<String>) -> Self {
        Self::bytes(200, "text/html; charset=utf-8", page.into().into_bytes())
    }

    /// A JSON document that is already encoded.
    pub fn json(text: impl Into<String>) -> Self {
        Self::bytes(200, "application/json", text.into().into_bytes())
    }

    /// A WAV sound.
    pub fn wav(data: Vec<u8>) -> Self {
        Self::bytes(200, "audio/wav", data)
    }

    /// A plain text answer with a status code.
    pub fn text(status: u16, message: &str) -> Self {
        Self::bytes(
            status,
            "text/plain; charset=utf-8",
            message.as_bytes().to_vec(),
        )
    }

    /// A JSON error with a status code, shown to the person using the page.
    pub fn error(status: u16, message: &str) -> Self {
        let body = format!("{{\"error\":\"{}\"}}", json_escape(message));
        Self::bytes(status, "application/json", body.into_bytes())
    }

    /// An answer of any type.
    pub fn bytes(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
        }
    }
}

/// A listening socket and the secret that unlocks it.
pub struct Server {
    listener: TcpListener,
    port: u16,
    token: String,
}

impl Server {
    /// Listen on `127.0.0.1`. Port `0` picks a free port.
    pub fn bind(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            port,
            token: new_token(),
        })
    }

    /// The port in use.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The secret every request has to carry as `t`.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The address to open in a browser.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/?t={}", self.port, self.token)
    }

    /// Answer requests until the process is stopped, or after `limit` connections.
    pub fn serve<F>(&self, limit: Option<usize>, handler: F) -> io::Result<()>
    where
        F: FnMut(&Request) -> Response + Send,
    {
        let handler = Mutex::new(handler);
        thread::scope(|scope| {
            for (count, stream) in self.listener.incoming().enumerate() {
                if let Ok(stream) = stream {
                    scope.spawn(|| {
                        if let Err(err) = self.answer(stream, &handler) {
                            eprintln!("request failed: {err}");
                        }
                    });
                }
                if limit.is_some_and(|max| count + 1 >= max) {
                    break;
                }
            }
        });
        Ok(())
    }

    fn answer<F>(&self, mut stream: TcpStream, handler: &Mutex<F>) -> io::Result<()>
    where
        F: FnMut(&Request) -> Response + Send,
    {
        let (request, host) = read_request(&mut stream)?;
        let response = if !self.host_is_allowed(&host) {
            Response::text(403, "forbidden")
        } else if query_value(&request.query, "t").as_deref() != Some(self.token.as_str()) {
            Response::text(404, "not found")
        } else {
            let mut guard = handler.lock().unwrap_or_else(PoisonError::into_inner);
            (*guard)(&request)
        };
        write_response(&mut stream, &response)
    }

    fn host_is_allowed(&self, host: &str) -> bool {
        host == format!("127.0.0.1:{}", self.port) || host == format!("localhost:{}", self.port)
    }
}

/// Try to open `url` in the default browser. Returns whether a program was started.
pub fn open_browser(url: &str) -> bool {
    let started = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).stdout(Stdio::null()).spawn()
    } else if cfg!(target_os = "windows") {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .stdout(Stdio::null())
            .spawn()
    } else {
        Command::new("xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .spawn()
    };
    started.is_ok()
}

/// Escape text for use inside a JSON string.
pub fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// Value of `name` in a `a=1&b=2` style string, with escapes decoded.
pub fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

/// Decode `%XX` escapes and `+` as a space. Invalid escapes are kept as they are.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = match (bytes.get(index + 1), bytes.get(index + 2)) {
            (Some(&high), Some(&low)) if bytes[index] == b'%' => hex(high).zip(hex(low)),
            _ => None,
        };
        match (bytes[index], escaped) {
            (_, Some((high, low))) => {
                out.push(high * 16 + low);
                index += 2;
            }
            (b'+', None) => out.push(b' '),
            (byte, None) => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn new_token() -> String {
    let mut token = String::new();
    for round in 0..2u32 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(std::process::id() ^ round);
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_request(stream: &mut TcpStream) -> io::Result<(Request, String)> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let bad = |message: &str| io::Error::new(io::ErrorKind::InvalidData, message.to_owned());
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = find(&data, b"\r\n\r\n") {
            break position;
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 || data.len() > MAX_REQUEST {
            return Err(bad("incomplete request"));
        }
        data.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&data[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (mut host, mut length) = (String::new(), 0usize);
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "host" => host = value.trim().to_owned(),
                "content-length" => length = value.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if length > MAX_REQUEST {
        return Err(bad("request body is too large"));
    }
    let mut body = data[header_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    let request = Request {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    Ok((request, host))
}

fn write_response(stream: &mut TcpStream, response: &Response) -> io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' data:\r\nConnection: close\r\n\r\n",
        response.status,
        response.content_type,
        response.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(port: u16, host: &str, target: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let request = format!(
            "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("read");
        answer
    }

    #[test]
    fn decodes_form_values() {
        assert_eq!(percent_decode("a%20b+c%2"), "a b c%2");
        assert_eq!(
            query_value("x=1&name=Ann%20Lee", "name").as_deref(),
            Some("Ann Lee")
        );
        assert_eq!(query_value("x=1", "y"), None);
    }

    #[test]
    fn escapes_json_text() {
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert_eq!(json_escape("\u{1}"), "\\u0001");
    }

    #[test]
    fn tokens_are_long_and_different() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn rejects_foreign_hosts_and_missing_tokens() {
        let server = Server::bind(0).expect("bind");
        let (port, token) = (server.port(), server.token().to_owned());
        thread::scope(|scope| {
            scope.spawn(|| {
                server
                    .serve(Some(4), |request| {
                        Response::text(200, &format!("hello {}", request.path))
                    })
                    .expect("serve");
            });
            let own = format!("127.0.0.1:{port}");
            assert!(fetch(port, &own, &format!("/a?t={token}"), "").ends_with("hello /a"));
            assert!(fetch(port, "evil.example", &format!("/a?t={token}"), "")
                .starts_with("HTTP/1.1 403"));
            assert!(fetch(port, &own, "/a", "").starts_with("HTTP/1.1 404"));
            assert!(fetch(port, &own, "/a?t=wrong", "").starts_with("HTTP/1.1 404"));
        });
    }

    #[test]
    fn form_fields_come_from_the_body() {
        let request = Request {
            query: "t=1".into(),
            body: "title=Buy+milk&n=3".into(),
            ..Request::default()
        };
        assert_eq!(request.param("title").as_deref(), Some("Buy milk"));
        assert_eq!(request.param("t").as_deref(), Some("1"));
    }
}
