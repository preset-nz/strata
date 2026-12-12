//! A stub model server on a local port, for tests that go through the agent
//! kit's real HTTP client.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Handler = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

/// Serves `handler`'s answer to every request, by the whole request (its
/// first line is the request line), and records them. Reads each request whole, as agent-kit's `serve_each`
/// does: answering early resets the connection under a large image upload.
pub fn serve(listener: TcpListener, handler: Handler) -> (String, Arc<Mutex<Vec<String>>>) {
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { break };
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 8192];
            while let Ok(n) = conn.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_lowercase();
                let Some(end) = text.find("\r\n\r\n") else {
                    if n == 0 {
                        break;
                    }
                    continue;
                };
                let length = text[..end]
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if n == 0 || got.len() >= end + 4 + length {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&got).to_string();
            log.lock().unwrap().push(text.clone());
            let (status, body) = handler(&text);
            let _ = write!(
                conn,
                "HTTP/1.1 {status} X\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, seen)
}
