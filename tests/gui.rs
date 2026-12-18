//! Starts the real window server of silver-sweep and talks to it like a browser would.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread;

use silver_sweep::app::App;
use silver_sweep::gui::Server;

fn fetch(port: u16, method: &str, target: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let request = format!(
        "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).expect("send");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("read");
    String::from_utf8_lossy(&answer).into_owned()
}

#[test]
fn the_window_serves_the_page_and_reports_mistakes() {
    let server = Server::bind(0).expect("bind");
    let (port, token) = (server.port(), server.token().to_owned());
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut app = App::new();
            server
                .serve(Some(4), move |request| app.handle(request))
                .expect("serve");
        });
        let page = fetch(port, "GET", &format!("/?t={token}"), "");
        assert!(
            page.starts_with("HTTP/1.1 200") && page.contains("Content-Security-Policy"),
            "{page}"
        );
        let mistake = fetch(port, "POST", &format!("/api/run?t={token}"), "path=");
        assert!(
            mistake.starts_with("HTTP/1.1 400") && mistake.contains("Choose a folder"),
            "{mistake}"
        );
        let info = fetch(port, "GET", &format!("/api/info?t={token}"), "");
        assert!(info.contains("\"task\""), "{info}");
        assert!(fetch(port, "POST", "/api/run", "path=.").starts_with("HTTP/1.1 404"));
    });
}
