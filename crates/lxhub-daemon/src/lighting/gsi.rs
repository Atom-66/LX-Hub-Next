//! Valve Game State Integration (GSI) HTTP endpoint.
//!
//! Valve games POST JSON game-state payloads to a loopback HTTP endpoint
//! configured in `gamestate_integration_*.cfg`. This module parses the subset
//! used by the daemon and serves it over a minimal dependency-free HTTP/1.1
//! server bound to `127.0.0.1`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{DaemonError, Result};

/// Normalized subset of a GSI payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GsiSummary {
    pub game: Option<String>,
    pub map_name: Option<String>,
    pub round_phase: Option<String>,
    pub player_health: Option<u32>,
    pub player_alive: Option<bool>,
    pub kills: Option<u32>,
}

/// Parses a raw GSI JSON body into a [`GsiSummary`].
pub fn parse_payload(body: &str) -> Result<GsiSummary> {
    let value: Value = serde_json::from_str(body)?;
    Ok(summarize(&value))
}

fn summarize(value: &Value) -> GsiSummary {
    let health = value
        .pointer("/player/state/health")
        .and_then(Value::as_u64);
    GsiSummary {
        game: value
            .pointer("/provider/name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                value
                    .pointer("/provider/appid")
                    .and_then(Value::as_u64)
                    .map(|appid| appid.to_string())
            }),
        map_name: value
            .pointer("/map/name")
            .and_then(Value::as_str)
            .map(str::to_string),
        round_phase: value
            .pointer("/round/phase")
            .and_then(Value::as_str)
            .map(str::to_string),
        player_health: health.map(|h| h as u32),
        player_alive: health.map(|h| h > 0),
        kills: value
            .pointer("/player/match_stats/kills")
            .and_then(Value::as_u64)
            .map(|k| k as u32),
    }
}

/// Index of the `\r\n\r\n` header terminator, if present.
pub fn header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Extracts the `Content-Length` value from raw header text.
pub fn content_length(headers: &str) -> Option<usize> {
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            return value.trim().parse().ok();
        }
    }
    None
}

/// Returns the request body slice once the full body has arrived.
pub fn extract_body(buf: &[u8]) -> Option<&[u8]> {
    let end = header_end(buf)?;
    let headers = std::str::from_utf8(&buf[..end]).ok()?;
    let len = content_length(headers).unwrap_or(0);
    let start = end + 4;
    let finish = start.checked_add(len)?;
    if buf.len() >= finish {
        Some(&buf[start..finish])
    } else {
        None
    }
}

/// Reads a single HTTP request body from `stream`.
fn read_body(stream: &mut TcpStream) -> Result<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(body) = extract_body(&buf) {
            return Ok(String::from_utf8_lossy(body).into_owned());
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            if let Some(end) = header_end(&buf) {
                let headers = String::from_utf8_lossy(&buf[..end]);
                if content_length(&headers).unwrap_or(0) == 0 {
                    return Ok(String::new());
                }
            }
            return Err(DaemonError::Gsi("incomplete request".to_string()));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 256 * 1024 {
            return Err(DaemonError::Gsi("request too large".to_string()));
        }
    }
}

/// Reads one request from `stream`, invokes `on_state` for valid payloads and
/// writes a minimal response.
pub fn handle_stream<F: FnMut(GsiSummary)>(mut stream: TcpStream, on_state: &mut F) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let body = read_body(&mut stream)?;
    let status = match parse_payload(&body) {
        Ok(summary) => {
            on_state(summary);
            "200 OK"
        }
        Err(_) => "400 Bad Request",
    };
    let response = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    Ok(())
}

/// Minimal HTTP/1.1 server that delivers parsed GSI payloads to a callback.
pub struct GsiServer {
    listener: TcpListener,
    addr: SocketAddr,
}

impl GsiServer {
    /// Binds to the given loopback address (e.g. `127.0.0.1:3000`).
    pub fn bind(addr: SocketAddr) -> Result<Self> {
        let listener = TcpListener::bind(addr)?;
        let addr = listener.local_addr()?;
        Ok(Self { listener, addr })
    }

    /// The actual bound address (useful when binding to port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Accepts a single connection, handles one request and returns.
    pub fn accept_one<F: FnMut(GsiSummary)>(&self, on_state: &mut F) -> Result<()> {
        let (stream, _) = self.listener.accept()?;
        handle_stream(stream, on_state)
    }

    /// Serves until `stop` is set, dispatching each parsed payload.
    pub fn serve<F: FnMut(GsiSummary)>(self, stop: Arc<AtomicBool>, mut on_state: F) {
        if self.listener.set_nonblocking(true).is_err() {
            return;
        }
        while !stop.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = handle_stream(stream, &mut on_state);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const SAMPLE: &str = r#"{
        "provider": { "name": "Counter-Strike: Global Offensive", "appid": 730 },
        "map": { "name": "de_dust2" },
        "round": { "phase": "live" },
        "player": { "state": { "health": 100 }, "match_stats": { "kills": 7 } }
    }"#;

    #[test]
    fn parses_gsi_payload() {
        let summary = parse_payload(SAMPLE).unwrap();
        assert_eq!(
            summary.game.as_deref(),
            Some("Counter-Strike: Global Offensive")
        );
        assert_eq!(summary.map_name.as_deref(), Some("de_dust2"));
        assert_eq!(summary.round_phase.as_deref(), Some("live"));
        assert_eq!(summary.player_health, Some(100));
        assert_eq!(summary.player_alive, Some(true));
        assert_eq!(summary.kills, Some(7));
    }

    #[test]
    fn parses_minimal_payload_with_defaults() {
        let summary = parse_payload(r#"{"provider":{"appid":12345}}"#).unwrap();
        assert_eq!(summary.game.as_deref(), Some("12345"));
        assert_eq!(summary.map_name, None);
        assert_eq!(summary.player_health, None);
        assert_eq!(summary.player_alive, None);
    }

    #[test]
    fn invalid_payload_is_an_error() {
        assert!(parse_payload("not json").is_err());
    }

    #[test]
    fn header_helpers_parse_requests() {
        let raw = b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 4\r\n\r\nabcd";
        assert_eq!(header_end(raw), Some(51));
        assert_eq!(extract_body(raw), Some(&b"abcd"[..]));
        assert_eq!(content_length("Content-Length: 12\r\n"), Some(12));
        assert_eq!(content_length("Host: x\r\n"), None);
        assert_eq!(
            extract_body(b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nab"),
            None
        );
    }

    #[test]
    fn gsi_server_round_trips_a_post() {
        let server = GsiServer::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = server.local_addr();
        let received: Arc<Mutex<Option<GsiSummary>>> = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&received);

        let handle = std::thread::spawn(move || {
            let mut on_state = |summary: GsiSummary| {
                *sink.lock().unwrap() = Some(summary);
            };
            server.accept_one(&mut on_state).unwrap();
        });

        let mut client = TcpStream::connect(addr).unwrap();
        let request = format!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            SAMPLE.len(),
            SAMPLE
        );
        client.write_all(request.as_bytes()).unwrap();
        client.flush().unwrap();

        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        handle.join().unwrap();

        assert!(response.starts_with("HTTP/1.1 200 OK"));
        let summary = received.lock().unwrap().clone().expect("payload delivered");
        assert_eq!(summary.map_name.as_deref(), Some("de_dust2"));
        assert_eq!(summary.kills, Some(7));
    }
}
