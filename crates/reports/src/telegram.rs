//! The few Telegram Bot API calls the report bot needs, over plain blocking
//! HTTPS. The bot token never appears in an error message.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

pub const API: &str = "https://api.telegram.org";

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct User {
    pub id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
}

impl User {
    pub fn display_name(&self) -> String {
        let full = format!("{} {}", self.first_name, self.last_name.clone().unwrap_or_default()).trim().to_string();
        if full.is_empty() { "Telegram user".into() } else { full }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Message {
    pub message_id: i64,
    pub chat: Chat,
    pub from: Option<User>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Callback {
    pub id: String,
    pub from: User,
    pub message: Option<Message>,
    pub data: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
    pub callback_query: Option<Callback>,
}

/// Why a call failed: Telegram's refusal or no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Telegram answered `ok: false` (409 = another computer runs this bot).
    Refused {
        code: i64,
        text: String,
        retry_after: Option<u64>,
    },
    Network(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused { code, text, .. } => write!(f, "Telegram {code}: {text}"),
            Error::Network(t) => write!(f, "{t}"),
        }
    }
}

pub struct Telegram {
    base: String,
    token: String,
    agent: ureq::Agent,
}

impl Telegram {
    pub fn new(token: &str, base: &str) -> Telegram {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        Telegram { base: base.trim_end_matches('/').to_string(), token: token.trim().to_string(), agent }
    }

    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{method}", self.base, self.token)
    }

    /// Error text without the token in it.
    fn scrub(&self, text: String) -> String {
        if self.token.is_empty() { text } else { text.replace(&self.token, "<token>") }
    }

    fn call(&self, method: &str, body: &Value) -> Result<Value, Error> {
        let mut resp = self.agent.post(&self.url(method)).send_json(body).map_err(|e| Error::Network(self.scrub(e.to_string())))?;
        let text = resp.body_mut().read_to_string().map_err(|e| Error::Network(self.scrub(e.to_string())))?;
        Self::result(&text)
    }

    fn result(text: &str) -> Result<Value, Error> {
        let v: Value = serde_json::from_str(text).map_err(|e| Error::Network(format!("bad answer: {e}")))?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(Error::Refused {
            code: v.get("error_code").and_then(Value::as_i64).unwrap_or(0),
            text: v.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
            retry_after: v.pointer("/parameters/retry_after").and_then(Value::as_u64),
        })
    }

    pub fn get_me(&self) -> Result<User, Error> {
        serde_json::from_value(self.call("getMe", &json!({}))?).map_err(|e| Error::Network(e.to_string()))
    }

    /// Long poll: waits up to `wait` seconds for new updates.
    pub fn get_updates(&self, offset: i64, wait: u64) -> Result<Vec<Update>, Error> {
        let body = json!({"offset": offset, "timeout": wait, "allowed_updates": ["message", "callback_query"]});
        serde_json::from_value(self.call("getUpdates", &body)?).map_err(|e| Error::Network(e.to_string()))
    }

    pub fn send(&self, chat: i64, html: &str, markup: Option<Value>) -> Result<i64, Error> {
        let mut body = json!({"chat_id": chat, "text": html, "parse_mode": "HTML", "disable_web_page_preview": true});
        if let Some(m) = markup {
            body["reply_markup"] = m;
        }
        Ok(self.call("sendMessage", &body)?.get("message_id").and_then(Value::as_i64).unwrap_or(0))
    }

    pub fn edit(&self, chat: i64, message: i64, html: &str, markup: Option<Value>) -> Result<(), Error> {
        let mut body = json!({"chat_id": chat, "message_id": message, "text": html, "parse_mode": "HTML"});
        if let Some(m) = markup {
            body["reply_markup"] = m;
        }
        self.call("editMessageText", &body).map(|_| ())
    }

    pub fn answer(&self, callback: &str, text: Option<&str>) -> Result<(), Error> {
        let mut body = json!({"callback_query_id": callback});
        if let Some(t) = text {
            body["text"] = json!(t);
        }
        self.call("answerCallbackQuery", &body).map(|_| ())
    }

    /// The command menu, for everyone or for one chat.
    pub fn set_commands(&self, commands: &[(&str, &str)], chat: Option<i64>) -> Result<(), Error> {
        let list: Vec<Value> = commands.iter().map(|(c, d)| json!({"command": c, "description": d})).collect();
        let mut body = json!({"commands": list});
        if let Some(c) = chat {
            body["scope"] = json!({"type": "chat", "chat_id": c});
        }
        self.call("setMyCommands", &body).map(|_| ())
    }

    /// Sends a file (multipart upload).
    pub fn send_document(&self, chat: i64, name: &str, bytes: &[u8], caption: &str) -> Result<(), Error> {
        let boundary = format!("alphapos{}", alpha_pos_api::new_key().replace('-', ""));
        let mut body = Vec::new();
        let mut field = |name: &str, value: &str| {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
        };
        field("chat_id", &chat.to_string());
        field("caption", caption);
        field("parse_mode", "HTML");
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"document\"; filename=\"{name}\"\r\nContent-Type: text/csv\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut resp = self
            .agent
            .post(&self.url("sendDocument"))
            .header("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..])
            .map_err(|e| Error::Network(self.scrub(e.to_string())))?;
        let text = resp.body_mut().read_to_string().map_err(|e| Error::Network(self.scrub(e.to_string())))?;
        Self::result(&text).map(|_| ())
    }
}
