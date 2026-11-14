//! The report bot against a fake Telegram server on loopback: pairing, the
//! owner's commands, page buttons, and strangers getting nothing.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use alpha_pos_core::model::{Order, OrderStatus, OrderType, PaymentLine, Ref};
use alpha_pos_core::{Money, time};
use alpha_pos_reports::{Bot, BotConfig, BotEvent, OrderSource, Owner, new_pairing};
use serde_json::{Value, json};

/// What the fake Telegram saw and will hand out.
#[derive(Default)]
struct Fake {
    updates: VecDeque<Value>,
    sent: Vec<(String, Value)>,
}

fn serve(fake: Arc<Mutex<Fake>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let fake = fake.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut length = 0usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; length];
                let _ = reader.read_exact(&mut body);
                let method = path.rsplit('/').next().unwrap_or("").to_string();
                let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let result = match method.as_str() {
                    "getMe" => json!({"id": 1, "first_name": "Reports", "username": "SmartReportsBot"}),
                    "getUpdates" => {
                        let next = fake.lock().unwrap().updates.pop_front();
                        match next {
                            Some(u) => json!([u]),
                            None => {
                                thread::sleep(Duration::from_millis(150));
                                json!([])
                            }
                        }
                    }
                    "sendMessage" => {
                        fake.lock().unwrap().sent.push((method.clone(), request.clone()));
                        json!({"message_id": 100})
                    }
                    "editMessageText" | "sendDocument" => {
                        fake.lock().unwrap().sent.push((method.clone(), request.clone()));
                        json!(true)
                    }
                    _ => json!(true),
                };
                let answer = json!({"ok": true, "result": result}).to_string();
                let mut s = stream;
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            });
        }
    });
    port
}

struct Till(Vec<Order>);

impl OrderSource for Till {
    fn orders(&self, _from: i64, _to: i64) -> Result<Vec<Order>, String> {
        Ok(self.0.clone())
    }
    fn status(&self) -> String {
        "Dev Manager · 127.0.0.1:8000".into()
    }
}

fn order(id: i64, minutes_ago: i64, total: i64, pays: &[(&str, i64)], who: &str) -> Order {
    let at = time::now() - minutes_ago * 60;
    let stamp = format!("{}T{}:00+05:00", iso_day(at), time::hm(at));
    Order {
        id,
        display_id: Some(json!(id)),
        order_type: OrderType::Pickup,
        status: OrderStatus::Completed,
        is_paid: true,
        total_amount: Money::from_sum(total),
        payments: pays.iter().map(|(m, a)| PaymentLine { method: (*m).into(), amount: Money::from_sum(*a) }).collect(),
        cashier: Some(Ref { id: Some(5), name: Some(who.into()), phone: None }),
        paid_at: Some(stamp.clone()),
        created_at: Some(stamp),
        ..Default::default()
    }
}

fn iso_day(unix: i64) -> String {
    let d = time::dmy(unix);
    let p: Vec<&str> = d.split('.').collect();
    format!("{}-{}-{}", p[2], p[1], p[0])
}

fn message(id: i64, from: i64, text: &str) -> Value {
    json!({"update_id": id, "message": {"message_id": id, "chat": {"id": from, "type": "private"},
        "from": {"id": from, "first_name": "Owner"}, "text": text}})
}

fn wait_until(fake: &Arc<Mutex<Fake>>, count: usize) -> Vec<(String, Value)> {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let sent = fake.lock().unwrap().sent.clone();
        if sent.len() >= count || Instant::now() > until {
            return sent;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_owner_pairs_and_gets_reports_strangers_do_not() {
    // Today's business day must contain the orders: only run the check
    // between 07:30 and 02:30 Tashkent time, when "a few minutes ago" is today.
    let local_hour = ((time::now() + time::TASHKENT).rem_euclid(86_400)) / 3600;
    if (3..8).contains(&local_hour) {
        return;
    }
    let fake = Arc::new(Mutex::new(Fake::default()));
    let port = serve(fake.clone());
    let (secret, hash) = new_pairing();
    {
        let mut f = fake.lock().unwrap();
        f.updates.push_back(message(1, 9, "/today")); // a stranger, before pairing
        f.updates.push_back(message(2, 7, &format!("/start {secret}")));
        f.updates.push_back(message(3, 7, "/today"));
        f.updates.push_back(message(4, 7, "/week"));
        f.updates.push_back(message(5, 7, "/orders"));
        f.updates.push_back(message(6, 9, &format!("/start {secret}"))); // the secret is used up
    }
    let till = Arc::new(Till(vec![order(1, 30, 73_000, &[("CASH", 100_000)], "Dilnoza"), order(2, 20, 50_000, &[("UZCARD", 50_000)], "Dilnoza")]));
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    let config = BotConfig {
        token: "123:TEST".into(),
        api_base: format!("http://127.0.0.1:{port}"),
        pairing: Some((hash, time::now() + 600)),
        daily: false,
        ..BotConfig::default()
    };
    let bot = Bot::start(config, till, move |e| seen.lock().unwrap().push(e));
    let sent = wait_until(&fake, 7);
    bot.stop();

    let texts: Vec<String> = sent.iter().map(|(_, b)| b["text"].as_str().unwrap_or("").to_string()).collect();
    let to = |chat: i64| sent.iter().filter(|(_, b)| b["chat_id"] == json!(chat)).count();
    assert!(texts[0].contains("faqat ulangan egaga"), "a stranger is turned away: {}", texts[0]);
    assert!(texts.iter().any(|t| t.contains("xavfsiz ulandi")), "pairing confirmed");
    let today = texts.iter().find(|t| t.contains("Bugungi savdo") && t.contains("To‘langan buyurtmalar")).expect("today's report");
    assert!(today.contains("<b>2 ta</b>"), "{today}");
    assert!(today.contains("123\u{a0}000 so‘m"), "sales: {today}");
    assert!(today.contains("Naqd · 1 ta · 73\u{a0}000 so‘m"), "cash net of change: {today}");
    assert!(texts.iter().any(|t| t.contains("7 kunlik savdo")), "week");
    assert!(texts.iter().any(|t| t.contains("Bugungi buyurtmalar") && t.contains("Sahifa 1/1")), "orders");
    assert!(texts.iter().any(|t| t.contains("muddati tugagan")), "a used secret does not pair again");
    assert_eq!(to(9), 2, "the stranger got only the two refusals");
    let events = events.lock().unwrap();
    assert!(events.iter().any(|e| matches!(e, BotEvent::Running(n) if n == "SmartReportsBot")));
    assert!(events.contains(&BotEvent::Paired(Owner { chat: 7, user: 7, name: "Owner".into() })));
}
