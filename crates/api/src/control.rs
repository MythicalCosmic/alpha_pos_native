//! The till server's control API: the old «Alpha POS» window's functions,
//! which the till now shows in Settings → Server.
//!
//! `POST http://127.0.0.1:<port>/api/<method>` with the per-install token
//! in `X-Control-Token` (the file `.control_token` next to the server's
//! data, readable only by the same Windows user) and the method's positional
//! arguments as a JSON array. Every answer is a JSON object with `ok`; a
//! method that fails says why in `error`. The server only listens on the
//! loopback address, so this works on the main till only.
//!
//! Blocking calls: run them off the UI thread.

use std::time::Duration;

use serde_json::Value;

/// The control API's own health answer (`GET /healthz`).
const HEALTH_MARKER: &str = "alphapos-control-ok";

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    /// Nothing answers on the control port: the server is not running (or
    /// is still starting its control service).
    #[error("the till server does not answer ({0})")]
    Down(String),
    /// The token was refused (another Windows user's install, or a token
    /// file that changed under a running server).
    #[error("the till server refused the control token")]
    Forbidden,
    /// This server has no such method (an older version).
    #[error("this till server version cannot do {0}")]
    Missing(String),
    /// The method ran and said no; the text is the server's own (English).
    #[error("{0}")]
    Failed(String),
    #[error("unexpected answer from the till server: {0}")]
    Bad(String),
}

impl ControlError {
    pub fn is_down(&self) -> bool {
        matches!(self, ControlError::Down(_))
    }
}

/// How long a method may take, as the server's own panel waits for it
/// (desktop/ui-src/src/bridge/methods.ts): backups and restores take long
/// on a weak PC with a big database.
pub fn timeout_for(method: &str) -> Duration {
    const S: u64 = 1;
    Duration::from_secs(match method {
        "db_restore" => 60 * 60 * S,
        "db_backup" => 30 * 60 * S,
        "run_setup" | "flush_database" | "factory_reset" => 10 * 60 * S,
        "check_updates_only" | "check_updates_now" | "setup_from_install_code" => 120 * S,
        m if m.starts_with("cloud_") && m != "cloud_full_push_status" => 120 * S,
        "send_order_audit_now" => 120 * S,
        "start_server" => 120 * S,
        "save_config" | "import_config" | "stop_server" | "telegram_test" | "send_fake_notification" | "save_local_telegram_audit"
        | "test_local_telegram_audit" | "license_register" | "license_plans" | "license_plan_change" | "license_heartbeat_now"
        | "license_deactivate" | "fiscal_test" | "engine_shutdown" | "engine_restart" => 60 * S,
        "app_logs" | "set_support_tunnel_enabled" | "fiscal_set_mode" | "set_order_audit_enabled" | "set_order_audit_auto_send" => 30 * S,
        _ => 15 * S,
    })
}

/// One till server's control API on this PC.
pub struct Control {
    port: u16,
    token: String,
    agent: ureq::Agent,
}

impl Control {
    pub fn new(port: u16, token: &str) -> Control {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(format!("AlphaPOS-Kassa/{}", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(2)))
            .build()
            .into();
        Control { port, token: token.trim().to_string(), agent }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Calls `method` with its positional `args` and the usual timeout.
    /// An answer with `ok: false` is `Failed(error)`.
    pub fn call(&self, method: &str, args: Value) -> Result<Value, ControlError> {
        self.call_within(method, args, timeout_for(method))
    }

    pub fn call_within(&self, method: &str, args: Value, wait: Duration) -> Result<Value, ControlError> {
        let answer = self.raw(method, args, wait)?;
        if answer.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err(ControlError::Failed(error_text(&answer, method)));
        }
        Ok(answer)
    }

    /// The answer object as it came, `ok: false` included (for the methods
    /// whose refusals carry fields: `not_configured`, `status`, `data`).
    pub fn raw(&self, method: &str, args: Value, wait: Duration) -> Result<Value, ControlError> {
        let args = match args {
            Value::Array(_) => args,
            Value::Null => Value::Array(Vec::new()),
            other => Value::Array(vec![other]),
        };
        let url = format!("http://127.0.0.1:{}/api/{method}", self.port);
        let body = serde_json::to_vec(&args).map_err(|e| ControlError::Bad(e.to_string()))?;
        let sent = self
            .agent
            .post(&url)
            .config()
            .timeout_global(Some(wait))
            .build()
            .header("X-Control-Token", &self.token)
            .header("Content-Type", "application/json")
            .send(&body[..]);
        let mut resp = sent.map_err(|e| ControlError::Down(e.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().map_err(|e| ControlError::Down(e.to_string()))?;
        let result = decode(status, &text, method);
        if let Err(e) = &result {
            match e {
                ControlError::Failed(_) | ControlError::Missing(_) => log::info!("control {method}: {e}"),
                _ => log::warn!("control {method}: {e}"),
            }
        }
        result
    }

    /// Whether the control service answers as the till server's own.
    pub fn healthy(&self) -> bool {
        let url = format!("http://127.0.0.1:{}/healthz", self.port);
        let req = self.agent.get(&url).config().timeout_global(Some(Duration::from_secs(2))).build();
        match req.call() {
            Ok(mut resp) => resp.status().is_success() && resp.body_mut().read_to_string().is_ok_and(|t| t.trim() == HEALTH_MARKER),
            Err(_) => false,
        }
    }
}

/// Reads one answer: an object with `ok`, or the server's refusals.
pub fn decode(status: u16, text: &str, method: &str) -> Result<Value, ControlError> {
    if status == 403 {
        return Err(ControlError::Forbidden);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| ControlError::Bad(format!("HTTP {status}: {}", text.chars().take(120).collect::<String>())))?;
    if status == 404 {
        return Err(ControlError::Missing(method.to_string()));
    }
    if !(200..300).contains(&status) {
        return Err(ControlError::Bad(format!("HTTP {status}: {}", error_text(&value, method))));
    }
    if !value.is_object() {
        return Err(ControlError::Bad(format!("{method}: not an object")));
    }
    Ok(value)
}

/// The `error` an answer carries, or a plain fallback.
pub fn error_text(answer: &Value, method: &str) -> String {
    let text = answer.get("error").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !text.is_empty() {
        return text.chars().take(400).collect();
    }
    // Some refusals (licence registration) carry the control center's message.
    if let Some(message) = answer.pointer("/data/message").and_then(Value::as_str).filter(|m| !m.trim().is_empty()) {
        return message.trim().chars().take(400).collect();
    }
    format!("{method} failed")
}

/// The letters and digits install codes are made of (no 0/O/1/I, which
/// read alike), as the control center makes them and the server checks them.
pub const CODE_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// "K7QD2MHX9TPA", "k7qd-2mhx-9tpa", "K7QD 2MHX 9TPA" -> "K7QD-2MHX-9TPA": an
/// install code from the control center as it is shown there (twelve of
/// CODE_ALPHABET). None when it cannot be one.
pub fn normalize_install_code(typed: &str) -> Option<String> {
    let chars: Vec<char> = typed.chars().filter(|c| !matches!(c, ' ' | '-' | '_' | '\u{a0}')).flat_map(char::to_uppercase).collect();
    if chars.len() != 12 || !chars.iter().all(|c| CODE_ALPHABET.contains(*c)) {
        return None;
    }
    let s: String = chars.into_iter().collect();
    Some(format!("{}-{}-{}", &s[0..4], &s[4..8], &s[8..12]))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use serde_json::json;

    use super::*;

    #[test]
    fn answers_are_read_as_the_panel_reads_them() {
        let ok = decode(200, r#"{"ok": true, "version": "1.0.51"}"#, "engine_info").unwrap();
        assert_eq!(ok["version"], "1.0.51");
        assert!(matches!(decode(403, r#"{"ok": false, "error": "forbidden"}"#, "x"), Err(ControlError::Forbidden)));
        assert!(matches!(decode(404, r#"{"ok": false, "error": "no method engine_info"}"#, "engine_info"), Err(ControlError::Missing(m)) if m == "engine_info"));
        assert!(matches!(decode(200, "[1, 2]", "x"), Err(ControlError::Bad(_))));
        assert!(matches!(decode(500, "<html>", "x"), Err(ControlError::Bad(_))));
        let refused = json!({"ok": false, "status": 400, "data": {"message": "Email already registered"}});
        assert_eq!(error_text(&refused, "license_register"), "Email already registered");
        assert_eq!(error_text(&json!({"ok": false}), "db_backup"), "db_backup failed");
    }

    #[test]
    fn install_codes_are_read_however_they_are_typed() {
        assert_eq!(normalize_install_code("k7qd-2mhx-9tpa").as_deref(), Some("K7QD-2MHX-9TPA"));
        assert_eq!(normalize_install_code(" K7QD 2MHX 9TPA ").as_deref(), Some("K7QD-2MHX-9TPA"));
        assert_eq!(normalize_install_code("K7QD2MHX9TPA").as_deref(), Some("K7QD-2MHX-9TPA"));
        assert_eq!(normalize_install_code("K7QD-2MHX"), None);
        assert_eq!(normalize_install_code("K7QD-2MHX-9TPÄ"), None);
        // 0, O, 1 and I are never in a code.
        assert_eq!(normalize_install_code("K7QD-2MHX-9TP0"), None);
        assert_eq!(normalize_install_code("K7QD-2MHX-9TPO"), None);
        assert_eq!(normalize_install_code("K7QD-2MHX-9TPI"), None);
    }

    #[test]
    fn timeouts_follow_the_servers_panel() {
        assert_eq!(timeout_for("db_restore"), Duration::from_secs(3600));
        assert_eq!(timeout_for("cloud_sync_now"), Duration::from_secs(120));
        assert_eq!(timeout_for("cloud_full_push_status"), Duration::from_secs(15));
        assert_eq!(timeout_for("server_status"), Duration::from_secs(15));
    }

    /// A one-request control server: checks the token, the path and the
    /// argument array, as the real one does.
    #[test]
    fn a_call_carries_the_token_and_the_arguments() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = vec![0u8; 8192];
                let mut got = 0;
                // Read the head and the body (Content-Length).
                loop {
                    let n = s.read(&mut buf[got..]).unwrap();
                    got += n;
                    let text = String::from_utf8_lossy(&buf[..got]).to_string();
                    if let Some(head_end) = text.find("\r\n\r\n") {
                        let len = text
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if got >= head_end + 4 + len || n == 0 {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&buf[..got]).to_string();
                let good = text.contains("x-control-token: secret") || text.contains("X-Control-Token: secret");
                let body = if good { r#"{"ok": true, "echo": "yes"}"# } else { r#"{"ok": false, "error": "forbidden"}"# };
                let code = if good { "200 OK" } else { "403 Forbidden" };
                write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                seen.push(text);
            }
            seen
        });
        let good = Control::new(port, "secret\n");
        let answer = good.call("db_restore", json!(["C:/backup.dump", true])).unwrap();
        assert_eq!(answer["echo"], "yes");
        let bad = Control::new(port, "wrong");
        assert!(matches!(bad.call("server_status", Value::Null), Err(ControlError::Forbidden)));
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("POST /api/db_restore HTTP/1.1"));
        assert!(seen[0].ends_with(r#"["C:/backup.dump",true]"#), "the arguments go as one JSON array: {}", seen[0]);
        assert!(seen[1].ends_with("[]"), "no arguments: an empty array");
    }

    #[test]
    fn nothing_listening_is_down() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let c = Control::new(port, "t");
        assert!(c.call("server_status", Value::Null).unwrap_err().is_down());
        assert!(!c.healthy());
    }
}
