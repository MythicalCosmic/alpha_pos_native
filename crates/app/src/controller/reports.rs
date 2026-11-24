//! Settings → Reports: the owner's Telegram sales bot (`alpha_pos_reports`).
//! The bot runs on its own thread and reads the till through the session of
//! whoever is signed in on this PC, like Smart POS did.

use crate::errors::Say;
use std::rc::Rc;
use std::sync::Arc;

use alpha_pos_api::{ApiError, OrderQuery};
use alpha_pos_core::model::Order;
use alpha_pos_core::time;
use alpha_pos_reports::{Bot, BotConfig, BotEvent, OrderSource, Owner, new_pairing};
use slint::{ComponentHandle, SharedString};

use super::App;
use crate::i18n::tr;
use crate::{AppWindow, Reports};

#[derive(Default)]
pub(super) struct ReportsState {
    bot: Option<Bot>,
    name: String,
    running: bool,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let r = ui.global::<Reports>();
    on!(app, r, on_connect, |app, token| app.reports_connect(&token));
    on!(app, r, on_disconnect, |app| app.reports_off());
    on!(app, r, on_pair, |app| app.reports_pair());
    on!(app, r, on_unpair, |app| app.reports_unpair());
    on!(app, r, on_set_daily, |app, on| app.reports_change(|t| t.daily = on));
    on!(app, r, on_set_daily_time, |app, text| {
        let text = text.trim().to_string();
        if valid_time(&text) {
            app.reports_change(|t| t.daily_time = text.clone());
        } else {
            app.toast(
                &tr(
                    "Vaqtni 03:00–23:59 oraligʻida kiriting, masalan 03:10",
                    "Укажите время с 03:00 до 23:59, например 03:10",
                    "Type a time from 03:00 to 23:59, e.g. 03:10",
                ),
                "bad",
            );
        }
    });
    on!(app, r, on_send_test, |app| {
        if let Some(bot) = app.reports.borrow().bot.as_ref() {
            bot.send_test();
        }
        app.toast(&tr("Sinov hisoboti yuborilmoqda", "Тестовый отчёт отправляется", "Sending a test report"), "good");
    });
    if !app.settings.borrow().telegram.token.is_empty() {
        app.reports_start();
    }
    app.render_reports();
}

impl App {
    fn reports_start(self: &Rc<Self>) {
        if let Some(bot) = self.reports.borrow_mut().bot.take() {
            bot.stop();
        }
        let t = self.settings.borrow().telegram.clone();
        let config = BotConfig {
            token: t.token.clone(),
            api_base: std::env::var("ALPHA_POS_TELEGRAM_API").unwrap_or_else(|_| alpha_pos_reports::telegram::API.into()),
            owner: (t.owner_chat != 0).then(|| Owner { chat: t.owner_chat, user: t.owner_user, name: t.owner_name.clone() }),
            pairing: None,
            daily: t.daily,
            daily_time: t.daily_time.clone(),
            last_daily: t.last_daily.clone(),
        };
        let bot = Bot::start(config, Arc::new(TillOrders), move |event| {
            let _ = slint::invoke_from_event_loop(move || super::with_app(|app| app.on_bot(event)));
        });
        {
            let mut st = self.reports.borrow_mut();
            st.bot = Some(bot);
            st.running = false;
        }
        let ui = self.ui();
        let r = ui.global::<Reports>();
        r.set_state("starting".into());
        r.set_note(tr("Telegram bilan ulanmoqda…", "Подключаемся к Telegram…", "Connecting to Telegram…"));
    }

    fn on_bot(self: &Rc<Self>, event: BotEvent) {
        let ui = self.ui();
        let r = ui.global::<Reports>();
        match event {
            BotEvent::Running(name) => {
                log::info!("Telegram reports: @{name} is running");
                {
                    let mut st = self.reports.borrow_mut();
                    st.name = name.clone();
                    st.running = true;
                }
                r.set_state("running".into());
                r.set_bot(format!("@{name}").into());
                r.set_note(format!("@{name} {}", tr("ishlayapti", "работает", "is running")).into());
            }
            BotEvent::Paired(owner) => {
                log::info!("Telegram reports: owner linked (chat {})", owner.chat);
                {
                    let mut s = self.settings.borrow_mut();
                    s.telegram.owner_chat = owner.chat;
                    s.telegram.owner_user = owner.user;
                    s.telegram.owner_name = owner.name.clone();
                    s.save();
                }
                r.set_pairing(false);
                self.toast(&format!("{}: {}", tr("Ega ulandi", "Владелец привязан", "Owner linked"), owner.name), "good");
                self.render_reports();
            }
            BotEvent::DailySent(day) => {
                log::info!("Telegram reports: morning report sent for {day}");
                let mut s = self.settings.borrow_mut();
                s.telegram.last_daily = day;
                s.save();
            }
            BotEvent::Problem(text) => {
                log::warn!("Telegram reports: {text}");
                if self.reports.borrow().running {
                    r.set_note(format!("{}: {text}", tr("Oxirgi xato", "Последняя ошибка", "Last problem")).into());
                } else {
                    r.set_state("problem".into());
                    r.set_note(text.into());
                }
            }
        }
    }

    fn reports_connect(self: &Rc<Self>, token: &str) {
        let token = token.trim().to_string();
        // "123456:ABC-…": digits, a colon, then the secret.
        let looks_right = token.split_once(':').is_some_and(|(id, secret)| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && secret.len() >= 20);
        if !looks_right {
            let ui = self.ui();
            let r = ui.global::<Reports>();
            r.set_state("problem".into());
            r.set_note(tr(
                "Token notoʻgʻri: @BotFather bergan toʻliq tokenni kiriting",
                "Неверный токен: вставьте полный токен от @BotFather",
                "That token is not right: paste the whole token from @BotFather",
            ));
            return;
        }
        {
            let mut s = self.settings.borrow_mut();
            if s.telegram.token != token {
                // Another bot: the old owner link does not carry over.
                s.telegram = crate::config::TelegramSettings { token, ..Default::default() };
            }
            s.save();
        }
        self.reports_start();
        self.render_reports();
    }

    fn reports_off(&self) {
        if let Some(bot) = self.reports.borrow_mut().bot.take() {
            bot.stop();
        }
        {
            let mut s = self.settings.borrow_mut();
            s.telegram.token.clear();
            s.save();
        }
        self.reports.borrow_mut().running = false;
        let ui = self.ui();
        let r = ui.global::<Reports>();
        r.set_state("off".into());
        r.set_note(tr("Hisobotlar oʻchirildi", "Отчёты выключены", "Reports are off"));
        self.render_reports();
    }

    fn reports_pair(&self) {
        let name = self.reports.borrow().name.clone();
        let (secret, hash) = new_pairing();
        if let Some(bot) = self.reports.borrow().bot.as_ref() {
            bot.update(|c| c.pairing = Some((hash, time::now() + 600)));
        }
        let link = format!("https://t.me/{name}?start={secret}");
        let ui = self.ui();
        let r = ui.global::<Reports>();
        r.set_pairing_qr(super::calls::qr_image(&link));
        r.set_pairing_link(link.into());
        r.set_pairing(true);
    }

    fn reports_unpair(&self) {
        {
            let mut s = self.settings.borrow_mut();
            s.telegram.owner_chat = 0;
            s.telegram.owner_user = 0;
            s.telegram.owner_name.clear();
            s.save();
        }
        if let Some(bot) = self.reports.borrow().bot.as_ref() {
            bot.update(|c| c.owner = None);
        }
        self.render_reports();
    }

    fn reports_change(&self, edit: impl FnOnce(&mut crate::config::TelegramSettings)) {
        let t = {
            let mut s = self.settings.borrow_mut();
            edit(&mut s.telegram);
            s.save();
            s.telegram.clone()
        };
        if let Some(bot) = self.reports.borrow().bot.as_ref() {
            bot.update(|c| {
                c.daily = t.daily;
                c.daily_time = t.daily_time.clone();
            });
        }
        self.render_reports();
    }

    pub(super) fn render_reports(&self) {
        let ui = self.ui();
        let r = ui.global::<Reports>();
        let t = self.settings.borrow().telegram.clone();
        r.set_token(t.token.clone().into());
        r.set_owner(if t.owner_chat != 0 { t.owner_name.into() } else { SharedString::new() });
        r.set_daily(t.daily);
        r.set_daily_time(t.daily_time.into());
        if t.token.is_empty() && self.reports.borrow().bot.is_none() {
            r.set_state("off".into());
        }
    }
}

/// The till, through whoever is signed in on this PC.
struct TillOrders;

impl OrderSource for TillOrders {
    fn orders(&self, from: i64, _to: i64) -> Result<Vec<Order>, String> {
        let Some(till) = super::current_till() else {
            return Err("kassa serveriga ulanmagan".into());
        };
        let mut all = Vec::new();
        // Newest first: read pages until they are older than `from`.
        for page in 1..=80 {
            let (list, pagination) = till.orders(&OrderQuery { page, per_page: 100, ..Default::default() }).map_err(|e| match e {
                ApiError::LoggedOut(_) => "kassada hech kim tizimga kirmagan — hisobot uchun kassir yoki menejer kirsin".to_string(),
                other => other.say(),
            })?;
            let oldest = list.iter().filter_map(|o| o.created_at.as_deref().and_then(time::parse)).min();
            all.extend(list);
            if !pagination.has_next || oldest.is_some_and(|t| t < from) {
                break;
            }
        }
        Ok(all)
    }

    fn status(&self) -> String {
        let base = super::current_till().map(|t| t.base().trim_start_matches("http://").to_string()).unwrap_or_else(|| "—".into());
        let who = super::current_user();
        if who.is_empty() { format!("{base} · hech kim kirmagan") } else { format!("{base} · {who}") }
    }
}

fn valid_time(text: &str) -> bool {
    text.split_once(':')
        .is_some_and(|(h, m)| h.len() == 2 && m.len() == 2 && h.parse::<u32>().is_ok_and(|h| (3..=23).contains(&h)) && m.parse::<u32>().is_ok_and(|m| m < 60))
}
