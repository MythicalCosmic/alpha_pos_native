//! Live order events from the till's WebSockets (`/ws/orders/`, `/ws/kds/`).
//! Events are wake-up hints: re-read the order over HTTP when one arrives.
//! Replaces the old client's 3-second polling of every screen.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tungstenite::Message;

#[derive(Debug, Clone)]
pub enum LiveEvent {
    Connected,
    /// An order was created or saved anywhere: this till, another till, the
    /// Telegram app (synced), a QR table order or the kitchen.
    Order {
        event: String,
        id: i64,
        number: String,
        status: String,
        origin: String,
        is_paid: bool,
    },
    /// Courier steps and locations (`order.status`, `courier.location` …).
    Courier {
        event: String,
        data: Value,
    },
    Disconnected(String),
}

pub struct LiveHandle {
    stop: Arc<AtomicBool>,
}

impl LiveHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for LiveHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Keeps one socket open (reconnecting with back-off) and calls `on_event`
/// from its own thread.
pub fn listen(base_http: &str, path: &str, on_event: impl Fn(LiveEvent) + Send + 'static) -> LiveHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let host = base_http.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string();
    let url = format!("ws://{host}{path}");
    thread::Builder::new()
        .name("live-orders".into())
        .spawn(move || {
            let mut wait = Duration::from_secs(1);
            while !flag.load(Ordering::Relaxed) {
                let began = Instant::now();
                match run(&host, &url, &flag, &on_event) {
                    Ok(()) => wait = Duration::from_secs(1),
                    Err(e) => {
                        log::info!("live updates {url}: {e}");
                        on_event(LiveEvent::Disconnected(e));
                        // A socket that worked for a while starts the back-off
                        // again; one that keeps failing waits up to 10 s.
                        wait = if began.elapsed() > Duration::from_secs(30) { Duration::from_secs(1) } else { (wait * 2).min(Duration::from_secs(10)) };
                    }
                }
                let mut slept = Duration::ZERO;
                while slept < wait && !flag.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(200));
                    slept += Duration::from_millis(200);
                }
            }
        })
        .expect("spawn live thread");
    LiveHandle { stop }
}

fn run(host: &str, url: &str, stop: &AtomicBool, on_event: &impl Fn(LiveEvent)) -> Result<(), String> {
    let addr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    stream.set_nodelay(true).ok();
    let (mut ws, _) = tungstenite::client(url, stream).map_err(|e| e.to_string())?;
    log::info!("live updates {url}: connected");
    on_event(LiveEvent::Connected);
    let mut quiet_rounds = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = ws.close(None);
            return Ok(());
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                quiet_rounds = 0;
                if let Some(ev) = parse(text.as_str()) {
                    on_event(ev);
                }
            }
            Ok(Message::Close(_)) => return Err("closed by the till".into()),
            Ok(_) => quiet_rounds = 0,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                // Quiet for a while: ping, and give up after two silent rounds.
                quiet_rounds += 1;
                if quiet_rounds > 2 {
                    return Err("no answer from the till".into());
                }
                ws.send(Message::Ping(Vec::new().into())).map_err(|e| e.to_string())?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// `{"channel": "orders", "event": "updated", "order": {...}}` or the courier
/// relay `{"event": "order.status", "data": {...}}`.
pub fn parse(text: &str) -> Option<LiveEvent> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("type").and_then(Value::as_str) == Some("connected") {
        return None;
    }
    let event = v.get("event").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(o) = v.get("order") {
        return Some(LiveEvent::Order {
            event,
            id: o.get("id").and_then(Value::as_i64)?,
            number: match o.get("display_id") {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(t)) => t.clone(),
                _ => String::new(),
            },
            status: o.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
            origin: o.get("order_origin").and_then(Value::as_str).unwrap_or("").to_string(),
            is_paid: o.get("is_paid").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    v.get("data").map(|d| LiveEvent::Courier { event, data: d.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_order_and_courier_events() {
        let e = parse(
            r#"{"channel": "orders", "event": "created", "order": {"id": 7, "display_id": 128, "status": "PREPARING", "order_origin": "TELEGRAM", "is_paid": true}}"#,
        );
        assert!(matches!(e, Some(LiveEvent::Order { id: 7, ref origin, ref number, is_paid: true, .. }) if origin == "TELEGRAM" && number == "128"));
        let c = parse(r#"{"event": "courier.location", "data": {"courier_id": 3, "lat": 41.3}}"#);
        assert!(matches!(c, Some(LiveEvent::Courier { ref event, .. }) if event == "courier.location"));
        assert!(parse(r#"{"type": "connected", "group": "orders"}"#).is_none());
        assert!(parse("not json").is_none());
    }
}
