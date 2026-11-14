//! The report bot: a background thread that long-polls Telegram, answers
//! only the paired owner, and sends the daily report after the business day
//! ends. Figures are read from the till each time (`OrderSource`), so the bot
//! never shows stale numbers and needs no database of its own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use alpha_pos_core::model::Order;
use alpha_pos_core::time;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::format;
use crate::report::{self, Day};
use crate::telegram::{Callback, Error, Message, Telegram};

/// Where the bot reads the orders (the till).
pub trait OrderSource: Send + Sync {
    /// Orders that may belong to [from, to) (Unix seconds), any status.
    fn orders(&self, from: i64, to: i64) -> Result<Vec<Order>, String>;
    /// How the till looks right now, in one line.
    fn status(&self) -> String;
}

/// The one person the bot answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owner {
    pub chat: i64,
    pub user: i64,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct BotConfig {
    pub token: String,
    pub api_base: String,
    pub owner: Option<Owner>,
    /// The SHA-256 of a one-time pairing secret, and when it expires.
    pub pairing: Option<(String, i64)>,
    pub daily: bool,
    /// "03:10": when the finished day's report goes out.
    pub daily_time: String,
    /// The last business day (ISO) whose report went out.
    pub last_daily: String,
}

impl Default for BotConfig {
    fn default() -> Self {
        BotConfig {
            token: String::new(),
            api_base: crate::telegram::API.into(),
            owner: None,
            pairing: None,
            daily: true,
            daily_time: "03:10".into(),
            last_daily: String::new(),
        }
    }
}

/// What the app hears from the bot (on the bot's thread).
#[derive(Clone, Debug, PartialEq)]
pub enum BotEvent {
    /// Connected to Telegram as @username.
    Running(String),
    Paired(Owner),
    DailySent(String),
    /// Something went wrong (shown in Settings).
    Problem(String),
}

enum Ask {
    TestReport,
}

pub struct Bot {
    shared: Arc<Mutex<BotConfig>>,
    stop: Arc<AtomicBool>,
    asks: mpsc::Sender<Ask>,
    thread: Option<thread::JoinHandle<()>>,
}

const PUBLIC: [(&str, &str); 2] = [("start", "Botni ulash"), ("help", "Yordam")];
const OWNER: [(&str, &str); 8] = [
    ("today", "Bugungi savdo"),
    ("yesterday", "Kecha yakunlangan savdo"),
    ("week", "Oxirgi 7 kun"),
    ("cashiers", "Bugun ishlagan kassirlar"),
    ("orders", "Bugungi buyurtmalar"),
    ("export", "Bugungi buyurtmalar CSV fayli"),
    ("status", "Kassa bilan aloqa"),
    ("help", "Barcha buyruqlar"),
];

/// A pairing secret for `https://t.me/<bot>?start=<secret>`, and its hash.
pub fn new_pairing() -> (String, String) {
    let secret = format!("{}{}", alpha_pos_api::new_key(), alpha_pos_api::new_key()).replace('-', "")[..48].to_string();
    let hash = hash(&secret);
    (secret, hash)
}

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

impl Bot {
    pub fn start(config: BotConfig, source: Arc<dyn OrderSource>, on_event: impl Fn(BotEvent) + Send + Sync + 'static) -> Bot {
        let shared = Arc::new(Mutex::new(config));
        let stop = Arc::new(AtomicBool::new(false));
        let (asks, inbox) = mpsc::channel();
        let runner = Runner { shared: shared.clone(), stop: stop.clone(), source, on_event: Box::new(on_event), inbox, daily: Default::default() };
        let thread = thread::Builder::new().name("report-bot".into()).spawn(move || runner.run()).ok();
        Bot { shared, stop, asks, thread }
    }

    pub fn config(&self) -> BotConfig {
        self.shared.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub fn update(&self, edit: impl FnOnce(&mut BotConfig)) {
        if let Ok(mut c) = self.shared.lock() {
            edit(&mut c);
        }
    }

    /// Sends the owner today's report now.
    pub fn send_test(&self) {
        let _ = self.asks.send(Ask::TestReport);
    }

    /// Stops polling. Returns at once: the thread ends after its current
    /// long poll (at most a few seconds), so the till never freezes on it.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        drop(self.thread.take());
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Runner {
    shared: Arc<Mutex<BotConfig>>,
    stop: Arc<AtomicBool>,
    source: Arc<dyn OrderSource>,
    on_event: Box<dyn Fn(BotEvent) + Send + Sync>,
    inbox: mpsc::Receiver<Ask>,
    daily: std::cell::RefCell<DailyRetry>,
}

/// The morning report waits quietly while the till cannot be read (nobody
/// signed in, the till PC off) and tries again later; the owner hears about
/// the delay once, not every few seconds.
#[derive(Default)]
struct DailyRetry {
    day: String,
    next_try: i64,
    failures: u32,
    warned: bool,
}

impl DailyRetry {
    /// 1, 2, 4, 8 … minutes, at most 15.
    fn wait(failures: u32) -> i64 {
        60 * (1i64 << failures.saturating_sub(1).min(4)).min(15)
    }
}

impl Runner {
    fn cfg(&self) -> BotConfig {
        self.shared.lock().map(|c| c.clone()).unwrap_or_default()
    }

    fn run(self) {
        let cfg = self.cfg();
        let tg = Telegram::new(&cfg.token, &cfg.api_base);
        let mut backoff = 1u64;
        let me = loop {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            match tg.get_me() {
                Ok(me) => break me,
                Err(e) => {
                    (self.on_event)(BotEvent::Problem(e.to_string()));
                    if matches!(e, Error::Refused { code: 401 | 404, .. }) {
                        return; // a wrong token never starts working by waiting
                    }
                    self.nap(backoff);
                    backoff = (backoff * 2).min(30);
                }
            }
        };
        (self.on_event)(BotEvent::Running(me.username.clone().unwrap_or_default()));
        let _ = tg.set_commands(&PUBLIC, None);
        if let Some(owner) = &cfg.owner {
            let _ = tg.set_commands(&OWNER, Some(owner.chat));
        }
        let mut offset = 0i64;
        backoff = 1;
        while !self.stop.load(Ordering::Relaxed) {
            while let Ok(ask) = self.inbox.try_recv() {
                match ask {
                    Ask::TestReport => {
                        if let Some(owner) = self.cfg().owner {
                            self.send_day(&tg, owner.chat, Day::latest(time::now()), "Bugungi sinov hisoboti", false);
                        }
                    }
                }
            }
            self.daily(&tg);
            match tg.get_updates(offset, 10) {
                Ok(updates) => {
                    backoff = 1;
                    for u in updates {
                        offset = offset.max(u.update_id + 1);
                        if let Some(m) = u.message {
                            self.on_message(&tg, &me.username.clone().unwrap_or_default(), m);
                        }
                        if let Some(c) = u.callback_query {
                            self.on_callback(&tg, c);
                        }
                    }
                }
                Err(e) => {
                    let text = match &e {
                        Error::Refused { code: 409, .. } => "Bu bot boshqa kompyuterda ham ishga tushirilgan: faqat bittasida qoldiring".to_string(),
                        other => other.to_string(),
                    };
                    (self.on_event)(BotEvent::Problem(text));
                    let wait = match e {
                        Error::Refused { retry_after: Some(s), .. } => s,
                        _ => backoff,
                    };
                    self.nap(wait);
                    backoff = (backoff * 2).min(30);
                }
            }
        }
        // Tell Telegram the last commands were handled, so the next start
        // does not answer them a second time.
        if offset > 0 {
            let _ = tg.get_updates(offset, 0);
        }
    }

    /// Sleeps in small steps so a stop is quick.
    fn nap(&self, secs: u64) {
        for _ in 0..secs * 4 {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
    }

    fn is_owner(&self, chat: &crate::telegram::Chat, from: i64) -> bool {
        self.cfg().owner.is_some_and(|o| o.chat == chat.id && o.user == from && chat.kind == "private")
    }

    fn on_message(&self, tg: &Telegram, bot_name: &str, m: Message) {
        let Some(text) = m.text.as_deref() else { return };
        let Some(from) = m.from.clone() else { return };
        let (command, arg) = parse_command(text, bot_name);
        let chat = m.chat.id;
        if command == "start" {
            self.on_start(tg, &m, &from, arg);
            return;
        }
        if command.is_empty() {
            return;
        }
        if !self.is_owner(&m.chat, from.id) {
            let _ = tg.send(chat, "🔒 Bu bot faqat ulangan egaga javob beradi.", None);
            return;
        }
        let today = Day::latest(time::now());
        match command.as_str() {
            "today" => {
                self.send_day(tg, chat, today, "Bugungi savdo", false);
            }
            "yesterday" => {
                self.send_day(tg, chat, today.prev(), "Kecha yakunlangan savdo", false);
            }
            "cashiers" => {
                self.send_day(tg, chat, today, "Bugun ishlagan kassirlar", true);
            }
            "week" => self.send_week(tg, chat, today),
            "orders" => self.send_orders(tg, chat, today, 1, None),
            "export" => self.send_csv(tg, chat, today),
            "status" => {
                let line = format!("✅ <b>Kassa</b>: {}\n🕒 {}", format::esc(&self.source.status()), time::hm(time::now()));
                let _ = tg.send(chat, &line, None);
            }
            _ => {
                let _ = tg.send(chat, &format::help(), None);
            }
        }
    }

    fn on_start(&self, tg: &Telegram, m: &Message, from: &crate::telegram::User, secret: &str) {
        let chat = m.chat.id;
        if self.is_owner(&m.chat, from.id) {
            let _ = tg.send(chat, &format::help(), None);
            return;
        }
        let cfg = self.cfg();
        let valid = m.chat.kind == "private" && !secret.is_empty() && cfg.pairing.as_ref().is_some_and(|(h, until)| *until > time::now() && *h == hash(secret));
        if !valid {
            let _ = tg.send(chat, "🔒 Ulanish havolasi yo‘q yoki muddati tugagan. Alpha POS kassasida yangi havola yarating.", None);
            return;
        }
        let owner = Owner { chat, user: from.id, name: from.display_name() };
        if let Ok(mut c) = self.shared.lock() {
            c.owner = Some(owner.clone());
            c.pairing = None;
        }
        (self.on_event)(BotEvent::Paired(owner.clone()));
        let _ = tg.set_commands(&OWNER, Some(chat));
        let _ = tg.send(chat, &format!("✅ <b>{}</b>, Alpha POS hisobotlari sizga xavfsiz ulandi.", format::esc(&owner.name)), None);
        self.send_day(tg, chat, Day::latest(time::now()), "Bugungi savdo", false);
    }

    fn on_callback(&self, tg: &Telegram, c: Callback) {
        let Some(m) = c.message.as_ref() else { return };
        if !self.is_owner(&m.chat, c.from.id) {
            let _ = tg.answer(&c.id, Some("Ruxsat yo‘q"));
            return;
        }
        let _ = tg.answer(&c.id, None);
        let data = c.data.unwrap_or_default();
        let today = Day::latest(time::now());
        if let Some(id) = data.strip_prefix("cashier:") {
            let Some(orders) = self.day_orders(tg, m.chat.id, today) else { return };
            let mine: Vec<&Order> = orders.iter().filter(|o| report::cashier(o).0 == id).collect();
            let name = mine.first().map(|o| report::cashier(o).1).unwrap_or_else(|| "Kassir".into());
            let s = report::summarize(mine, |_| true);
            let _ = tg.send(m.chat.id, &format::cashier(&name, today, &s), None);
        } else if let Some(page) = data.strip_prefix("orders:").and_then(|p| p.parse::<usize>().ok()) {
            self.send_orders(tg, m.chat.id, today, page, Some(m.message_id));
        }
    }

    /// The day's orders, or None after telling the owner why not.
    fn day_orders(&self, tg: &Telegram, chat: i64, day: Day) -> Option<Vec<Order>> {
        let (from, to) = day.span();
        // Orders paid in the day may have been created a little before it.
        match self.source.orders(from - 12 * 3600, to) {
            Ok(list) => Some(list.into_iter().filter(|o| report::on_day(o, day)).collect()),
            Err(why) => {
                let _ = tg.send(chat, &format!("⚠️ Kassadan maʼlumot olib boʻlmadi: {}", format::esc(&why)), None);
                None
            }
        }
    }

    fn send_day(&self, tg: &Telegram, chat: i64, day: Day, title: &str, buttons: bool) -> bool {
        let Some(orders) = self.day_orders(tg, chat, day) else { return false };
        self.send_day_of(tg, chat, day, title, buttons, &orders)
    }

    fn send_day_of(&self, tg: &Telegram, chat: i64, day: Day, title: &str, buttons: bool, orders: &[Order]) -> bool {
        let s = report::summarize(orders, |_| true);
        let markup = buttons.then(|| {
            let rows: Vec<Value> =
                s.cashiers.iter().take(12).map(|c| json!([{"text": format!("👤 {}", c.label), "callback_data": format!("cashier:{}", c.key)}])).collect();
            json!({"inline_keyboard": rows})
        });
        let parts = format::chunks(&format::day(title, day, &s));
        let last = parts.len().saturating_sub(1);
        let mut ok = true;
        for (i, part) in parts.iter().enumerate() {
            ok &= tg.send(chat, part, if i == last { markup.clone() } else { None }).is_ok();
        }
        ok
    }

    fn send_week(&self, tg: &Telegram, chat: i64, last: Day) {
        let first = Day(last.0 - 6);
        let (from, _) = first.span();
        let (_, to) = last.span();
        let orders = match self.source.orders(from - 12 * 3600, to) {
            Ok(list) => list,
            Err(why) => {
                let _ = tg.send(chat, &format!("⚠️ Kassadan maʼlumot olib boʻlmadi: {}", format::esc(&why)), None);
                return;
            }
        };
        let all = report::summarize(&orders, |o| report::stamp(o).and_then(Day::of).is_some_and(|d| d >= first && d <= last));
        let days: Vec<(Day, report::Summary)> = (first.0..=last.0).map(|d| (Day(d), report::summarize(&orders, |o| report::on_day(o, Day(d))))).collect();
        for part in format::chunks(&format::week(first, last, &all, &days)) {
            let _ = tg.send(chat, &part, None);
        }
    }

    fn send_orders(&self, tg: &Telegram, chat: i64, day: Day, page: usize, edit: Option<i64>) {
        let Some(mut orders) = self.day_orders(tg, chat, day) else { return };
        orders.sort_by_key(|o| std::cmp::Reverse(report::stamp(o).unwrap_or(0)));
        let pages = orders.len().div_ceil(format::PAGE).max(1);
        let page = page.clamp(1, pages);
        let slice: Vec<&Order> = orders.iter().skip((page - 1) * format::PAGE).take(format::PAGE).collect();
        let text = format::orders("Bugungi buyurtmalar", &slice, page, pages, orders.len());
        let mut nav = Vec::new();
        if page > 1 {
            nav.push(json!({"text": "⬅️ Oldingi", "callback_data": format!("orders:{}", page - 1)}));
        }
        if page < pages {
            nav.push(json!({"text": "Keyingi ➡️", "callback_data": format!("orders:{}", page + 1)}));
        }
        let markup = (!nav.is_empty()).then(|| json!({"inline_keyboard": [nav]}));
        let text = format::chunks(&text).into_iter().next().unwrap_or_default();
        let _ = match edit {
            Some(id) => tg.edit(chat, id, &text, markup),
            None => tg.send(chat, &text, markup).map(|_| ()),
        };
    }

    fn send_csv(&self, tg: &Telegram, chat: i64, day: Day) {
        let Some(orders) = self.day_orders(tg, chat, day) else { return };
        let refs: Vec<&Order> = orders.iter().collect();
        let name = format!("buyurtmalar-{}.csv", day.iso());
        if let Err(e) = tg.send_document(chat, &name, &format::csv(&refs), &format!("🧾 {} · {} ta", day.label(), refs.len())) {
            let _ = tg.send(chat, &format!("⚠️ Fayl yuborilmadi: {}", format::esc(&e.to_string())), None);
        }
    }

    /// The finished day's report, once, after the owner's time.
    fn daily(&self, tg: &Telegram) {
        let cfg = self.cfg();
        let (Some(owner), true) = (cfg.owner, cfg.daily) else { return };
        let Some(day) = report::scheduled_day(time::now(), &cfg.daily_time) else { return };
        if cfg.last_daily == day.iso() {
            return;
        }
        let now = time::now();
        {
            let mut r = self.daily.borrow_mut();
            if r.day != day.iso() {
                *r = DailyRetry { day: day.iso(), ..DailyRetry::default() };
            }
            if now < r.next_try {
                return;
            }
        }
        let (from, to) = day.span();
        match self.source.orders(from - 12 * 3600, to) {
            Ok(list) => {
                let orders: Vec<Order> = list.into_iter().filter(|o| report::on_day(o, day)).collect();
                if self.send_day_of(tg, owner.chat, day, "Kunlik yakuniy hisobot", false, &orders) {
                    if let Ok(mut c) = self.shared.lock() {
                        c.last_daily = day.iso();
                    }
                    (self.on_event)(BotEvent::DailySent(day.iso()));
                } else {
                    // Telegram did not take it: try again in a minute.
                    self.daily.borrow_mut().next_try = now + 60;
                }
            }
            Err(why) => {
                let mut r = self.daily.borrow_mut();
                r.failures += 1;
                r.next_try = now + DailyRetry::wait(r.failures);
                (self.on_event)(BotEvent::Problem(format!("kunlik hisobot kutmoqda: {why}")));
                if r.failures >= 3 && !r.warned {
                    r.warned = true;
                    let text = format!(
                        "⏳ {} kunlik hisoboti hali yuborilmadi: kassadan maʼlumot olib boʻlmadi ({}). Kassa ishlaganda oʻzi yuboriladi.",
                        day.label(),
                        format::esc(&why)
                    );
                    let _ = tg.send(owner.chat, &text, None);
                }
            }
        }
    }
}

/// "/today@SmartBot extra" -> ("today", "extra"); not a command -> ("", "").
pub fn parse_command<'a>(text: &'a str, bot: &str) -> (String, &'a str) {
    let text = text.trim();
    let Some(rest) = text.strip_prefix('/') else { return (String::new(), "") };
    let (head, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let (name, at) = head.split_once('@').unwrap_or((head, ""));
    if !at.is_empty() && !bot.is_empty() && !at.eq_ignore_ascii_case(bot) {
        return (String::new(), "");
    }
    (name.to_lowercase(), arg.trim())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_morning_report_waits_longer_each_time() {
        let waits: Vec<i64> = (1..=7).map(super::DailyRetry::wait).collect();
        assert_eq!(waits, vec![60, 120, 240, 480, 900, 900, 900]);
    }

    use super::*;

    #[test]
    fn commands_are_read_like_telegram_sends_them() {
        assert_eq!(parse_command("/today", "SmartBot"), ("today".into(), ""));
        assert_eq!(parse_command("/start abc123", "SmartBot"), ("start".into(), "abc123"));
        assert_eq!(parse_command("/week@SmartBot", "SmartBot"), ("week".into(), ""));
        assert_eq!(parse_command("/week@OtherBot", "SmartBot"), ("".into(), ""));
        assert_eq!(parse_command("hello", "SmartBot"), ("".into(), ""));
        let (secret, h) = new_pairing();
        assert_eq!(secret.len(), 48);
        assert_eq!(hash(&secret), h);
    }
}
