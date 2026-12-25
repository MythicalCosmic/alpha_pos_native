//! Settings → Server: the till server's control center (what the old
//! «Alpha POS» window had) as native screens over its control API. Status,
//! Cloud sync, Licence, Backups, Updates, Support, Logs, Fiscal, Owner audit
//! bot and Advanced; managers and admins only, on a main till only (the
//! control API listens on this PC's loopback address). Anything disruptive
//! asks first; anything that loses data asks for a typed word and the
//! signed-in manager's PIN.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_api::control::ControlError;
use serde_json::{Map, Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::App;
use super::engine::{entry_line, plain_line};
use crate::engine::{self, Seen};
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, BackupRow, ConfigRow, Fact, Keyboard, LogLine, PlanRow, Prefs, ServerPanel};

/// The first Server section in Prefs.section; the others follow it.
pub(super) const FIRST: i32 = 20;
const MASK: &str = "••••••••";

/// What waits for an answer in a question.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    Restore(String),
    Stop,
    Flush,
    Reset,
    Deactivate,
    Restart,
    FullPull,
    FiscalLive,
    EngineUpdate,
}

#[derive(Default)]
pub(super) struct ServerState {
    /// The paths of the backups, as listed.
    backups: Vec<String>,
    /// The plans as listed: id, and whether it is the current one.
    plans: Vec<(String, bool)>,
    /// The log entries as read (raw), newest last.
    logs: Vec<LogLine>,
    /// The server's settings as read, and what was typed over them.
    config: Vec<(String, String)>,
    draft: HashMap<String, String>,
    secrets: HashSet<String>,
    admin: Option<(String, String)>,
    /// The question that is open, and the PIN typed for it.
    pending: Option<Act>,
    pin: String,
    places: Vec<PathBuf>,
    /// Watches a full push or a server update while it runs.
    poll: Timer,
}

fn fact(label: SharedString, value: impl Into<SharedString>, tone: &str) -> Fact {
    Fact { label, value: value.into(), tone: tone.into() }
}

fn text(v: &Value, path: &str) -> String {
    match v.pointer(path) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn int(v: &Value, path: &str) -> i64 {
    v.pointer(path).and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).or_else(|| n.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0)
}

fn truthy(v: &Value, path: &str) -> bool {
    match v.pointer(path) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim().to_lowercase().as_str(), "true" | "1" | "yes" | "on"),
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

/// "2026-12-25T09:14:03+05:00" -> "25.12.2026 09:14"; anything else as it is.
pub(super) fn when(iso: &str) -> String {
    let iso = iso.trim();
    if iso.len() >= 16 && iso.as_bytes().get(4) == Some(&b'-') && iso.as_bytes().get(7) == Some(&b'-') {
        let (y, m, d, hm) = (&iso[0..4], &iso[5..7], &iso[8..10], &iso[11..16]);
        return format!("{d}.{m}.{y} {hm}");
    }
    if iso.is_empty() { "—".into() } else { iso.to_string() }
}

/// 1536 -> "1.5 KB".
pub(super) fn size(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    match b {
        b if b >= 1024.0 * 1024.0 * 1024.0 => format!("{:.1} GB", b / 1024.0 / 1024.0 / 1024.0),
        b if b >= 1024.0 * 1024.0 => format!("{:.1} MB", b / 1024.0 / 1024.0),
        b if b >= 1024.0 => format!("{:.0} KB", b / 1024.0),
        b => format!("{b:.0} B"),
    }
}

/// "1250000.00" -> "1 250 000", "1250.5" -> "1 250.50": an amount as the
/// control center sends it, readable; anything else as it is.
pub(super) fn money(raw: &str) -> String {
    let raw = raw.trim();
    let (int, frac) = raw.split_once('.').unwrap_or((raw, ""));
    let digits = int.trim_start_matches('-');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return raw.to_string();
    }
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    let frac = frac.trim_end_matches('0');
    let sign = if int.starts_with('-') { "-" } else { "" };
    if frac.is_empty() { format!("{sign}{out}") } else { format!("{sign}{out}.{frac:0<2}") }
}

/// 8100 -> "2 h 15 min".
fn uptime(secs: i64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 { format!("{h} {} {m} {}", tr("soat", "ч", "h"), tr("daq", "мин", "min")) } else { format!("{m} {}", tr("daq", "мин", "min")) }
}

/// The phase words of the start-up screen, for the Status page.
fn phase_text(phase: &str) -> (SharedString, &'static str) {
    match phase {
        "ready" => (tr("Ishlayapti", "Работает", "Running"), "ok"),
        "starting_database" => (tr("Maʼlumotlar bazasi ishga tushirilmoqda…", "Запускаем базу данных…", "Starting the database…"), "warn"),
        "migrating" => (tr("Maʼlumotlar bazasi yangilanmoqda…", "Обновляем базу данных…", "Updating the database…"), "warn"),
        "starting_server" => (tr("Server ishga tushirilmoqda…", "Запускаем сервер…", "Starting the server…"), "warn"),
        "stopping" => (tr("Kassa serveri toʻxtamoqda…", "Сервер кассы останавливается…", "The till server is stopping…"), "warn"),
        "failed" => (tr("Xato bilan toʻxtadi", "Остановился с ошибкой", "Stopped with an error"), "bad"),
        _ => (tr("Ishlayapti", "Работает", "Running"), "ok"),
    }
}

/// Which group of Advanced a server setting is shown under, and its place.
fn group_of(key: &str) -> (u8, SharedString) {
    match key {
        "BRANCH_ID" | "DEPLOYMENT_MODE" | "PORT" => (0, tr("Umumiy", "Общие", "General")),
        "SYNC_ENABLED" | "CLOUD_SYNC_URL" | "CLOUD_SYNC_TOKEN" => (1, tr("Bulut sinxronlash", "Облачная синхронизация", "Cloud sync")),
        k if k.starts_with("SUPPORT_TUNNEL_") => (2, tr("Masofaviy yordam", "Удалённая поддержка", "Remote support")),
        "LICENSE_CONTROL_CENTER_URL" | "ALPHA_POS_UPDATE_URL" => (3, tr("Litsenziya va yangilanishlar", "Лицензия и обновления", "Licence and updates")),
        k if k.starts_with("LOCAL_TELEGRAM_") => (5, tr("Egasi uchun audit boti", "Бот аудита для владельца", "Owner audit bot")),
        k if k.starts_with("TELEGRAM_") || k.starts_with("ORDER_AUDIT_") => (4, "Telegram".into()),
        k if k.starts_with("FISCAL") => (6, tr("Fiskal", "Фискализация", "Fiscal")),
        _ => (7, tr("Boshqa", "Другое", "Other")),
    }
}

/// The values a setting can take (a choice), or none (typed).
fn choices_of(key: &str) -> &'static [&'static str] {
    match key {
        "DEPLOYMENT_MODE" => &["local", "cloud"],
        "SYNC_ENABLED" | "SUPPORT_TUNNEL_ENABLED" | "LOCAL_TELEGRAM_AUDIT_ENABLED" | "LOCAL_TELEGRAM_ORDER_RECORDED_ENABLED" | "LOCAL_TELEGRAM_ORDER_PAID_ENABLED"
        | "LOCAL_TELEGRAM_SHIFT_REPORT_ENABLED" => &["True", "False"],
        "FISCAL_BLOCK_ON_FAILURE" => &["true", "false"],
        "FISCALIZATION_MODE" => &["off", "mock", "sandbox", "live"],
        "FISCAL_PROVIDER" => &["mock", "multikassa"],
        "LOCAL_TELEGRAM_SHIFT_REPORT_FORMAT" => &["TXT", "MD"],
        _ => &[],
    }
}

const FISCAL_MODES: [&str; 4] = ["off", "mock", "sandbox", "live"];

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let p = ui.global::<ServerPanel>();
    on!(app, p, on_refresh, |app| app.load_status());
    on!(app, p, on_start_engine, |app| app.server_start_engine());
    // Cloud sync.
    on!(app, p, on_save_sync, |app, url, branch, token| app.save_sync(&url, &branch, &token));
    on!(app, p, on_set_sync_enabled, |app, on| app.save_config_now(
        "save",
        json!({"SYNC_ENABLED": if on { "True" } else { "False" }}),
        if on { tr("Sinxronlash yoqildi", "Синхронизация включена", "Sync is on") } else { tr("Sinxronlash oʻchirildi", "Синхронизация выключена", "Sync is off") },
        21
    ));
    on!(app, p, on_test_cloud, |app| app.simple(
        "test",
        "cloud_test_connection",
        json!([]),
        tr("Bulut serveri javob berdi", "Облачный сервер отвечает", "The cloud server answers"),
        21
    ));
    on!(app, p, on_sync_now, |app| app.simple("sync", "cloud_sync_now", json!([]), tr("Sinxronlandi", "Синхронизировано", "Synced"), 21));
    on!(app, p, on_pull, |app| app.simple("pull", "cloud_pull", json!([]), tr("Oʻzgarishlar olindi", "Изменения получены", "Changes fetched"), 21));
    on!(app, p, on_full_push, |app| app.full_push());
    on!(app, p, on_resend_failed, |app| app.resend_failed());
    on!(app, p, on_full_pull, |app| app.ask(
        Act::FullPull,
        tr("Hammasini qaytadan olishmi?", "Получить всё заново?", "Fetch everything again?"),
        tr(
            "Kassa serveri bulutdagi barcha maʼlumotlarni boshidan oladi. Bu bir necha daqiqa davom etishi mumkin; kassa ishlashda davom etadi.",
            "Сервер кассы заново получит все данные из облака. Это может занять несколько минут; касса продолжает работать.",
            "The till server fetches all the cloud's data from the start. It may take a few minutes; the till keeps working.",
        ),
        tr("Qaytadan olish", "Получить заново", "Fetch again"),
    ));
    // Licence.
    on!(app, p, on_check_licence, |app| app.check_licence_now());
    on!(app, p, on_load_plans, |app| app.load_plans());
    on!(app, p, on_pick_plan, |app, i| app.ui().global::<ServerPanel>().set_plan(i));
    on!(app, p, on_register, |app, email| app.register_licence(&email));
    on!(app, p, on_change_plan, |app| app.change_plan());
    on!(app, p, on_deactivate, |app| app.danger(
        Act::Deactivate,
        tr("Litsenziyani oʻchirishmi?", "Отключить лицензию?", "Deactivate the licence?"),
        tr(
            "Kassa litsenziyasiz ishlamaydi: qayta roʻyxatdan oʻtkazilguncha barcha kassalar toʻxtaydi.",
            "Без лицензии касса не работает: все кассы остановятся до новой регистрации.",
            "Without a licence the till does not work: every till stops until it is registered again.",
        ),
        "DEACTIVATE",
        tr("Oʻchirish", "Отключить", "Deactivate"),
    ));
    // Backups.
    on!(app, p, on_backup_now, |app| app.backup_now());
    on!(app, p, on_list_backups, |app| app.load_backups());
    on!(app, p, on_restore, |app, i| {
        let path = app.server.borrow().backups.get(i as usize).cloned();
        let name = app.ui().global::<ServerPanel>().get_backups().iter().nth(i as usize).map(|b| format!("{} ({})", b.when, b.name)).unwrap_or_default();
        if let Some(path) = path {
            app.danger(
                Act::Restore(path),
                tr("Nusxani tiklashmi?", "Восстановить копию?", "Restore this backup?"),
                format!(
                    "{} {name}\n{}",
                    tr("Bugungi maʼlumotlar oʻrniga shu nusxa qoʻyiladi:", "Вместо сегодняшних данных будет эта копия:", "This copy replaces today's data:"),
                    tr(
                        "Undan keyingi buyurtmalar va smenalar yoʻqoladi. Avval bugungi maʼlumotlarning xavfsizlik nusxasi olinadi.",
                        "Заказы и смены после неё пропадут. Сначала будет сделана страховочная копия сегодняшних данных.",
                        "Orders and shifts after it are lost. A safety copy of today's data is made first.",
                    )
                )
                .into(),
                "RESTORE",
                tr("Tiklash", "Восстановить", "Restore"),
            );
        }
    });
    // Updates.
    on!(app, p, on_check_engine_update, |app| app.check_engine_update());
    on!(app, p, on_install_engine_update, |app| {
        let v = app.ui().global::<ServerPanel>().get_engine_available();
        app.ask(
            Act::EngineUpdate,
            format!("{} {v}?", tr("Kassa serverini yangilash:", "Обновить сервер кассы до", "Update the till server to")).into(),
            tr(
                "Server yangilanish uchun bir daqiqaga toʻxtaydi; kassalar uni kutadi. Buyurtmalar saqlanadi.",
                "Сервер остановится примерно на минуту; кассы подождут. Заказы сохранятся.",
                "The server stops for about a minute to install it; the tills wait. Orders are kept.",
            ),
            tr("Yangilash", "Обновить", "Update"),
        );
    });
    // Support.
    on!(app, p, on_set_tunnel, |app, on| app.set_tunnel(on));
    // Logs.
    on!(app, p, on_load_logs, |app| app.load_logs());
    on!(app, p, on_set_log_source, |app, i| {
        app.ui().global::<ServerPanel>().set_log_source(i);
        app.load_logs();
    });
    on!(app, p, on_set_log_level, |app, i| {
        app.ui().global::<ServerPanel>().set_log_level(i);
        app.render_logs();
    });
    on!(app, p, on_pick_log, |app, i| app.ui().global::<ServerPanel>().set_log_picked(i));
    on!(app, p, on_export_logs, |app, i| app.export_logs(i as usize));
    // Fiscal.
    on!(app, p, on_set_fiscal_mode, |app, i| {
        if i == 3 {
            app.ask(
                Act::FiscalLive,
                tr("Fiskal «Jonli» rejimgami?", "Фискализация в режиме «Боевой»?", "Fiscal receipts live?"),
                tr(
                    "Har bir sotuv soliq xizmatida roʻyxatdan oʻtkaziladi. Buning uchun fiskal maʼlumotlar Kengaytirilgan boʻlimida toʻgʻri boʻlishi kerak.",
                    "Каждая продажа будет регистрироваться в налоговой. Для этого фискальные данные в разделе «Дополнительно» должны быть верными.",
                    "Every sale is registered with the tax service. The fiscal details in Advanced must be right for this.",
                ),
                tr("Jonli", "Боевой", "Go live"),
            );
            app.ui().global::<ServerPanel>().set_fiscal_mode(i);
        } else {
            app.set_fiscal_mode(FISCAL_MODES[(i as usize).min(3)]);
        }
    });
    on!(app, p, on_test_fiscal, |app| app.simple("fiscal-test", "fiscal_test", json!([]), tr("Sinov cheki tasdiqlandi", "Тестовый чек подтверждён", "The test receipt was confirmed"), 27));
    // Owner audit bot.
    on!(app, p, on_set_audit, |app, key, on| app.save_audit(json!({ key.as_str(): on })));
    on!(app, p, on_set_audit_format, |app, i| app.save_audit(json!({"report_format": if i == 1 { "MD" } else { "TXT" }})));
    on!(app, p, on_save_audit_token, |app, token| {
        if !token.trim().is_empty() {
            app.save_audit(json!({"bot_token": token.trim()}));
        }
    });
    on!(app, p, on_save_audit_chats, |app, chats| app.save_audit(json!({"chat_ids": chats.trim()})));
    on!(app, p, on_test_audit, |app| app.simple(
        "audit-test",
        "test_local_telegram_audit",
        json!([]),
        tr("Sinov xabari yuborildi", "Тестовое сообщение отправлено", "The test message was sent"),
        28
    ));
    // Advanced.
    on!(app, p, on_load_config, |app| app.load_config());
    on!(app, p, on_edit_config, |app, key, value| app.edit_config(&key, &value));
    on!(app, p, on_save_config, |app| app.save_config());
    on!(app, p, on_discard_config, |app| {
        app.server.borrow_mut().draft.clear();
        app.render_config();
    });
    on!(app, p, on_show_admin, |app| app.show_admin());
    on!(app, p, on_restart_engine, |app| app.ask(
        Act::Restart,
        tr("Serverni qayta ishga tushirishmi?", "Перезапустить сервер?", "Restart the server?"),
        tr(
            "Bir daqiqaga hech bir kassa buyurtma olmaydi. Buyurtmalar saqlanadi.",
            "Примерно минуту кассы не будут принимать заказы. Заказы сохранятся.",
            "For about a minute no till takes orders. Orders are kept.",
        ),
        tr("Qayta ishga tushirish", "Перезапустить", "Restart"),
    ));
    on!(app, p, on_stop_engine, |app| app.danger(
        Act::Stop,
        tr("Serverni toʻxtatishmi?", "Остановить сервер?", "Stop the server?"),
        tr(
            "Qayta ishga tushirilmaguncha hech bir kassa va ofitsiant telefoni ishlamaydi.",
            "Пока сервер не запустят снова, ни одна касса и ни один телефон официанта не работают.",
            "No till and no waiter's phone works until it is started again.",
        ),
        "STOP",
        tr("Toʻxtatish", "Остановить", "Stop"),
    ));
    on!(app, p, on_flush_database, |app| app.danger(
        Act::Flush,
        tr("Maʼlumotlar bazasini tozalashmi?", "Очистить базу данных?", "Empty the database?"),
        tr(
            "Barcha buyurtmalar, menyu, xodimlar va smenalar oʻchiriladi; sozlamalar qoladi. Avval nusxa oling.",
            "Будут удалены все заказы, меню, сотрудники и смены; настройки останутся. Сначала сделайте копию.",
            "Every order, the menu, the staff and the shifts are deleted; the settings stay. Make a backup first.",
        ),
        "EMPTY",
        tr("Tozalash", "Очистить", "Empty it"),
    ));
    on!(app, p, on_factory_reset, |app| app.danger(
        Act::Reset,
        tr("Hammasini oʻchirishmi?", "Удалить всё?", "Delete everything?"),
        tr(
            "Maʼlumotlar bazasi, sozlamalar, kalitlar va jurnallar oʻchiriladi. Server keyin yangidek sozlanadi (oʻrnatish kodi bilan).",
            "Будут удалены база данных, настройки, ключи и журналы. Затем сервер настраивается заново (кодом установки).",
            "The database, settings, keys and logs are deleted. The server is then set up again from new (with an install code).",
        ),
        "RESET",
        tr("Hammasini oʻchirish", "Удалить всё", "Delete everything"),
    ));
    // Questions.
    on!(app, p, on_ask_answer, |app, yes| app.ask_answer(yes));
    on!(app, p, on_danger_typed, |app, typed| app.danger_typed(&typed));
    on!(app, p, on_danger_digit, |app, d| app.danger_digit(&d));
    on!(app, p, on_danger_erase, |app| {
        app.server.borrow_mut().pin.pop();
        app.render_pin();
    });
    on!(app, p, on_danger_confirm, |app| app.danger_confirm());
    on!(app, p, on_danger_cancel, |app| app.danger_close());
}

impl App {
    /// A Server section was opened: what it shows is asked for.
    pub(super) fn server_opened(self: &Rc<Self>, section: i32) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let (main, address) = {
            let s = self.settings.borrow();
            (s.is_main(), s.server.trim_start_matches("http://").to_string())
        };
        p.set_main_till(main);
        p.set_main_address(address.into());
        p.set_installed(engine::installed() || engine::read_state().is_some());
        let places = engine::export_places();
        p.set_export_places(ModelRc::new(VecModel::from(
            places
                .iter()
                .map(|(label, _)| -> SharedString {
                    if label.is_empty() {
                        tr("Ish stoliga nusxalash", "Скопировать на рабочий стол", "Copy to the desktop")
                    } else {
                        format!("{} {label}", tr("Nusxalash:", "Скопировать на", "Copy to")).into()
                    }
                })
                .collect::<Vec<_>>(),
        )));
        self.server.borrow_mut().places = places.into_iter().map(|(_, p)| p).collect();
        if !main || !self.can_manage() {
            return;
        }
        match section {
            20 => self.load_status(),
            21 => self.load_cloud(),
            22 => self.load_licence(),
            23 => self.load_backups(),
            24 => self.load_engine_update(),
            25 => self.load_support(),
            26 => self.load_logs(),
            27 => self.load_fiscal(),
            28 => self.load_audit(),
            29 => {
                if self.server.borrow().config.is_empty() {
                    self.load_config();
                }
            }
            _ => {}
        }
    }

    /// Runs control API calls off the UI thread: `busy` names the button
    /// that waits ("" for a quiet load); a server that does not answer turns
    /// the page into «not running».
    fn control<T: Send + 'static>(
        self: &Rc<Self>,
        busy: &str,
        lane: Lane,
        job: impl FnOnce(&alpha_pos_api::control::Control) -> Result<T, ControlError> + Send + 'static,
        done: impl FnOnce(&Rc<App>, Result<T, ControlError>) + 'static,
    ) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if !busy.is_empty() {
            if !p.get_busy().is_empty() {
                return;
            }
            p.set_busy(busy.into());
        }
        let weak = Rc::downgrade(self);
        let busy = busy.to_string();
        spawn(
            lane,
            move || match engine::control() {
                Some(c) => job(&c),
                None => Err(ControlError::Down("no control token".into())),
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let p = ui.global::<ServerPanel>();
                if !busy.is_empty() && p.get_busy() == busy.as_str() {
                    p.set_busy(SharedString::new());
                }
                match &res {
                    Err(e) if e.is_down() => app.server_down(e),
                    Err(ControlError::Forbidden) => app.server_down(&ControlError::Forbidden),
                    _ => p.set_reachable(true),
                }
                done(&app, res);
            },
        );
    }

    fn server_down(&self, e: &ControlError) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        p.set_reachable(false);
        let note = match (e, engine::seen()) {
            (ControlError::Forbidden, _) => tr(
                "Kassa serveri boshqaruv kalitini qabul qilmadi: u boshqa Windows foydalanuvchisi uchun oʻrnatilgan boʻlishi mumkin.",
                "Сервер кассы не принял ключ управления: возможно, он установлен для другого пользователя Windows.",
                "The till server refused the control key: it may be installed for another Windows user.",
            )
            .to_string(),
            (_, Seen::Running(s)) => format!("{} ({})", tr("Server ishga tushmoqda, boshqaruvi hali javob bermayapti.", "Сервер запускается, управление ещё не отвечает.", "The server is starting; its controls do not answer yet."), phase_text(&s.phase).0),
            (_, Seen::Stopped) => tr(
                "Kassa serveri ishlamayapti. Uni shu yerda ishga tushiring; kompyuter yoqilganda u oʻzi ham ishga tushadi.",
                "Сервер кассы не запущен. Запустите его здесь; при включении компьютера он запускается сам.",
                "The till server is not running. Start it here; it also starts by itself when the computer starts.",
            )
            .to_string(),
            (_, Seen::Absent) => tr(
                "Bu kompyuterda kassa serveri oʻrnatilmagan. Uni Alpha POS oʻrnatuvchisi «Asosiy kassa» sifatida oʻrnatadi.",
                "На этом компьютере нет сервера кассы. Его ставит установщик Alpha POS в режиме «Основная касса».",
                "There is no till server on this computer. The Alpha POS setup installs it for a main till.",
            )
            .to_string(),
        };
        p.set_down_note(note.into());
    }

    /// A call whose answer is just «done» or «no»: a toast either way, then
    /// the page is read again.
    fn simple(self: &Rc<Self>, busy: &str, method: &'static str, args: Value, ok: SharedString, section: i32) {
        self.control(busy, Lane::EngineLong, move |c| c.call(method, args), move |app, res| {
            match res {
                Ok(_) => app.toast(&ok, "good"),
                Err(e) => app.control_failed(&e),
            }
            app.reload(section);
        });
    }

    fn control_failed(&self, e: &ControlError) {
        let text = match e {
            ControlError::Missing(_) => tr(
                "Bu kassa serveri versiyasi buni qila olmaydi — uni yangilang.",
                "Эта версия сервера кассы так не умеет — обновите её.",
                "This till server version cannot do that: update it.",
            )
            .to_string(),
            ControlError::Down(_) | ControlError::Forbidden => tr("Kassa serveri javob bermayapti", "Сервер кассы не отвечает", "The till server does not answer").to_string(),
            ControlError::Failed(m) | ControlError::Bad(m) => m.clone(),
        };
        self.toast(&text, "bad");
    }

    /// Reads a section again if it is still on screen.
    fn reload(self: &Rc<Self>, section: i32) {
        if self.ui().global::<Prefs>().get_section() == section {
            self.server_opened(section);
        }
    }

    // --- Status -------------------------------------------------------------------

    fn load_status(self: &Rc<Self>) {
        self.control(
            "refresh",
            Lane::Engine,
            |c| {
                let info = c.call("engine_info", json!([]));
                let status = c.call("server_status", json!([]))?;
                let sync = c.call("sync_status", json!([])).unwrap_or(Value::Null);
                let dead = c.call("cloud_dead_letters", json!([])).unwrap_or(Value::Null);
                let errors = c.call("app_logs", json!(["error", 5])).unwrap_or(Value::Null);
                Ok((info, status, sync, dead, errors))
            },
            |app, res| {
                let Ok((info, status, sync, dead, errors)) = res else { return };
                app.render_status(info.ok(), &status, &sync, &dead, &errors);
            },
        );
    }

    fn render_status(&self, info: Option<Value>, status: &Value, sync: &Value, dead: &Value, errors: &Value) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let state = engine::read_state().unwrap_or_default();
        let info = info.unwrap_or(Value::Null);
        let phase = Some(text(&info, "/phase")).filter(|p| !p.is_empty()).unwrap_or(state.phase.clone());
        let version = Some(text(&info, "/version")).filter(|v| !v.is_empty()).unwrap_or(state.version.clone());
        let (words, tone) = phase_text(&phase);
        let running = status.get("running").and_then(Value::as_bool).unwrap_or(false);
        let (headline, tone) = if running && tone == "ok" {
            (format!("{words}{}", if version.is_empty() { String::new() } else { format!(" · v{version}") }), "ok")
        } else if !running && tone == "ok" {
            (tr("POS server toʻxtatilgan", "POS-сервер остановлен", "The POS server is stopped").to_string(), "bad")
        } else {
            (words.to_string(), tone)
        };
        p.set_headline(headline.into());
        p.set_headline_tone(tone.into());

        let mut rows = Vec::new();
        if !version.is_empty() {
            rows.push(fact(tr("Versiya", "Версия", "Version"), format!("v{version}"), ""));
        }
        let up = int(&info, "/uptime_s");
        if up > 0 {
            rows.push(fact(tr("Ishlayapti", "Работает", "Running for"), uptime(up), ""));
        }
        // engine_info: local_pos_url on this PC, pos_url on the LAN (1.0.51).
        let local = Some(text(&info, "/local_pos_url")).filter(|u| !u.is_empty()).unwrap_or_else(|| format!("http://127.0.0.1:{}", state.pos_port()));
        rows.push(fact(tr("Bu kompyuterda", "На этом компьютере", "On this computer"), local.clone(), ""));
        let mut lan: Vec<String> = Vec::new();
        for url in std::iter::once(text(&info, "/pos_url"))
            .chain(info.get("lan_addresses").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string))
        {
            let url = url.trim().to_string();
            if !url.is_empty() && url != local && !url.contains("127.0.0.1") && !lan.contains(&url) {
                lan.push(url);
            }
        }
        if lan.is_empty() {
            lan = text(status, "/lan_ip").split(',').filter(|s| !s.trim().is_empty()).map(|ip| format!("http://{}:{}", ip.trim(), state.pos_port())).collect();
        }
        if !lan.is_empty() {
            rows.push(fact(tr("Tarmoqda (telefonlar, terminallar)", "В сети (телефоны, терминалы)", "On the network (phones, terminals)"), lan.join(", "), ""));
        }
        let host = text(&info, "/hostname");
        if !host.is_empty() {
            rows.push(fact(tr("Kompyuter nomi", "Имя компьютера", "Computer name"), host, ""));
        }
        let mode = Some(text(&info, "/mode")).filter(|m| !m.is_empty()).unwrap_or(state.mode.clone());
        if !mode.is_empty() {
            let headless = mode == "headless";
            rows.push(fact(
                tr("Rejim", "Режим", "Mode"),
                if headless { tr("bitta dastur (oynasiz)", "одна программа (без окна)", "one app (no window)") } else { tr("eski oyna", "старое окно", "the old window") },
                if headless { "ok" } else { "warn" },
            ));
        }
        let db_error = text(status, "/database/error");
        let db_warning = text(status, "/database/warning");
        rows.push(if !db_error.is_empty() {
            fact(tr("Maʼlumotlar bazasi", "База данных", "Database"), db_error, "bad")
        } else if !db_warning.is_empty() {
            fact(tr("Maʼlumotlar bazasi", "База данных", "Database"), db_warning, "warn")
        } else {
            fact(tr("Maʼlumotlar bazasi", "База данных", "Database"), tr("joyida", "в порядке", "fine"), "ok")
        });
        let setup_error = text(status, "/setup_error");
        if !setup_error.is_empty() {
            rows.push(fact(tr("Sozlash", "Настройка", "Setup"), setup_error, "bad"));
        }
        if let Some(workers) = status.get("workers").and_then(Value::as_object) {
            let alive = workers.values().filter(|w| truthy(w, "/alive")).count();
            let troubled: Vec<String> = workers.iter().filter_map(|(name, w)| Some(format!("{name}: {}", text(w, "/last_error"))).filter(|_| !text(w, "/last_error").is_empty())).collect();
            rows.push(fact(
                tr("Fon ishlari", "Фоновые задачи", "Background workers"),
                if troubled.is_empty() {
                    format!("{alive} / {} {}", workers.len(), tr("ishlayapti", "работают", "running"))
                } else {
                    troubled.join("; ")
                },
                if troubled.is_empty() { "ok" } else { "warn" },
            ));
        }
        let data = text(&info, "/data_dir");
        rows.push(fact(tr("Maʼlumotlar papkasi", "Папка данных", "Data folder"), if data.is_empty() { engine::data_dir().display().to_string() } else { data }, ""));
        p.set_status(ModelRc::new(VecModel::from(rows)));
        p.set_queue(ModelRc::new(VecModel::from(queue_facts(sync, dead))));
        let errors = super::engine::log_lines(errors, 5).into_iter().rev().collect::<Vec<_>>();
        p.set_recent_errors(ModelRc::new(VecModel::from(errors)));
    }

    // --- Cloud sync --------------------------------------------------------------

    fn load_cloud(self: &Rc<Self>) {
        self.control(
            "",
            Lane::Engine,
            |c| {
                let config = c.call("get_config", json!([]))?;
                let sync = c.call("sync_status", json!([])).unwrap_or(Value::Null);
                let dead = c.call("cloud_dead_letters", json!([])).unwrap_or(Value::Null);
                let push = c.call("cloud_full_push_status", json!([])).unwrap_or(Value::Null);
                Ok((config, sync, dead, push))
            },
            |app, res| {
                let Ok((config, sync, dead, push)) = res else { return };
                let ui = app.ui();
                let p = ui.global::<ServerPanel>();
                p.set_sync_url(text(&config, "/config/CLOUD_SYNC_URL").into());
                p.set_sync_branch(text(&config, "/config/BRANCH_ID").into());
                p.set_sync_token_set(!text(&config, "/config/CLOUD_SYNC_TOKEN").is_empty());
                p.set_sync_enabled(truthy(&config, "/config/SYNC_ENABLED"));
                p.set_sync_facts(ModelRc::new(VecModel::from(queue_facts(&sync, &dead))));
                app.render_push(&push);
            },
        );
    }

    fn save_sync(self: &Rc<Self>, url: &str, branch: &str, token: &str) {
        let url = url.trim();
        if !url.is_empty() && !url.starts_with("https://") && !url.starts_with("http://") {
            self.toast(&tr("Bulut manzili https:// bilan boshlanadi", "Адрес облака начинается с https://", "The cloud address starts with https://"), "bad");
            return;
        }
        let mut values = Map::new();
        values.insert("CLOUD_SYNC_URL".into(), json!(url));
        values.insert("BRANCH_ID".into(), json!(branch.trim()));
        if !token.trim().is_empty() {
            values.insert("CLOUD_SYNC_TOKEN".into(), json!(token.trim()));
        }
        self.save_config_now("save", Value::Object(values), tr("Saqlandi", "Сохранено", "Saved"), 21);
    }

    /// Saves some of the server's settings at once (only these keys).
    fn save_config_now(self: &Rc<Self>, busy: &str, values: Value, ok: SharedString, section: i32) {
        self.control(busy, Lane::Engine, move |c| c.call("save_config", json!([values])), move |app, res| {
            match res {
                Ok(answer) => {
                    let restart = truthy(&answer, "/restart_required");
                    app.ui().global::<ServerPanel>().set_restart_needed(restart);
                    if restart {
                        app.toast(&tr("Saqlandi — server qayta ishga tushirilishi kerak", "Сохранено — нужен перезапуск сервера", "Saved: the server needs a restart"), "");
                    } else {
                        app.toast(&ok, "good");
                    }
                }
                Err(e) => app.control_failed(&e),
            }
            app.reload(section);
        });
    }

    fn full_push(self: &Rc<Self>) {
        self.control("push", Lane::EngineLong, |c| c.call("cloud_full_push_start", json!([])), |app, res| match res {
            Ok(answer) => {
                app.toast(&tr("Hammasi qaytadan yuborilmoqda", "Всё отправляется заново", "Everything is being sent again"), "good");
                app.render_push(&answer);
                app.watch(Duration::from_secs(2), |app| {
                    app.control("", Lane::Engine, |c| c.call("cloud_full_push_status", json!([])), |app, res| {
                        if let Ok(answer) = res {
                            let running = app.render_push(&answer);
                            if !running {
                                app.server.borrow().poll.stop();
                            }
                        }
                    });
                });
            }
            Err(e) => app.control_failed(&e),
        });
    }

    /// Shows a full push; true while it still runs.
    fn render_push(&self, answer: &Value) -> bool {
        let state = text(answer, "/push/state");
        let note = match state.as_str() {
            "" | "idle" => String::new(),
            "queueing" | "pushing" => format!(
                "{} · {} {} · {} {}",
                tr("Hammasi qaytadan yuborilmoqda", "Всё отправляется заново", "Everything is being sent again"),
                int(answer, "/push/queued"),
                tr("navbatga qoʻyildi", "в очереди", "queued"),
                int(answer, "/push/pending"),
                tr("qoldi", "осталось", "left")
            ),
            "done" => tr("Hammasi yuborildi", "Всё отправлено", "Everything was sent").to_string(),
            other => format!("{other}: {}", text(answer, "/push/last_error")),
        };
        self.ui().global::<ServerPanel>().set_push_note(note.into());
        matches!(state.as_str(), "queueing" | "pushing")
    }

    fn resend_failed(self: &Rc<Self>) {
        self.control("resend", Lane::EngineLong, |c| c.raw("cloud_resync_failed", json!([]), alpha_pos_api::control::timeout_for("cloud_resync_failed")), |app, res| {
            match res {
                Ok(answer) => {
                    let n = int(&answer, "/requeued");
                    if answer.get("ok").and_then(Value::as_bool) == Some(false) {
                        app.toast(
                            &format!("{} {n} · {}", tr("Qayta navbatga qoʻyildi:", "Снова в очереди:", "Queued again:"), alpha_pos_api::control::error_text(&answer, "cloud_resync_failed")),
                            "bad",
                        );
                    } else {
                        app.toast(&format!("{} {n}", tr("Qayta yuborildi:", "Отправлено снова:", "Sent again:")), "good");
                    }
                }
                Err(e) => app.control_failed(&e),
            }
            app.reload(21);
        });
    }

    // --- Licence -----------------------------------------------------------------

    fn load_licence(self: &Rc<Self>) {
        self.control("", Lane::Engine, |c| c.call("license_status", json!([])), |app, res| {
            let Ok(answer) = res else { return };
            app.render_licence(&answer);
        });
    }

    fn render_licence(&self, answer: &Value) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let l = answer.get("license").cloned().unwrap_or(Value::Null);
        let status = text(&l, "/status").to_uppercase();
        let active = status == "ACTIVE";
        p.set_licence_active(active);
        p.set_licence_state(
            match status.as_str() {
                "ACTIVE" => tr("Faol", "Активна", "Active"),
                "EXPIRED" => tr("Muddati tugagan", "Срок истёк", "Expired"),
                "SUSPENDED" => tr("Toʻxtatilgan", "Приостановлена", "Suspended"),
                "" | "UNREGISTERED" | "INACTIVE" => tr("Roʻyxatdan oʻtmagan", "Не зарегистрирована", "Not registered"),
                other => other.into(),
            }
            .into(),
        );
        let mut rows = Vec::new();
        for (label, value) in [
            (tr("Tashkilot", "Организация", "Organisation"), text(&l, "/org_name")),
            (tr("Tarif", "Тариф", "Plan"), text(&l, "/plan")),
            (tr("Toʻlangan muddat", "Оплачено до", "Paid until"), when(&text(&l, "/expires_at"))),
            (tr("Balans", "Баланс", "Balance"), Some(text(&l, "/balance")).filter(|b| !b.is_empty()).map(|b| format!("{} UZS", money(&b))).unwrap_or_default()),
            (tr("Oxirgi tekshiruv", "Последняя проверка", "Last check"), when(&text(&l, "/last_heartbeat_at"))),
            (tr("Email", "Email", "Email"), text(&l, "/email")),
            (tr("Boshqaruv markazi", "Центр управления", "Control center"), text(&l, "/control_center_url")),
        ] {
            if !value.is_empty() && value != "—" {
                rows.push(fact(label, value, ""));
            }
        }
        let days = l.get("days_remaining").and_then(Value::as_i64);
        if let Some(d) = days {
            rows.insert(0, fact(tr("Qolgan kunlar", "Осталось дней", "Days left"), d.to_string(), if d <= 3 { "bad" } else if d <= 7 { "warn" } else { "ok" }));
        }
        p.set_licence(ModelRc::new(VecModel::from(rows)));
        let warn = if truthy(&l, "/warn") { text(&l, "/last_message") } else { String::new() };
        p.set_licence_warning(warn.into());
        p.set_licence_email(text(&l, "/email").into());
        // The current plan is marked once the plans are there.
        let current = text(&l, "/plan").to_lowercase();
        let mut s = self.server.borrow_mut();
        for (id, cur) in s.plans.iter_mut() {
            *cur = active && !current.is_empty() && id.to_lowercase() == current;
        }
    }

    fn check_licence_now(self: &Rc<Self>) {
        self.control("beat", Lane::EngineLong, |c| c.raw("license_heartbeat_now", json!([]), Duration::from_secs(60)), |app, res| {
            match res {
                Ok(answer) if answer.get("ok").and_then(Value::as_bool) != Some(false) => {
                    app.toast(&tr("Litsenziya tekshirildi", "Лицензия проверена", "The licence was checked"), "good");
                }
                Ok(answer) => app.toast(&alpha_pos_api::control::error_text(&answer, "license_heartbeat_now"), "bad"),
                Err(e) => app.control_failed(&e),
            }
            app.reload(22);
        });
    }

    fn load_plans(self: &Rc<Self>) {
        self.control("plans", Lane::EngineLong, |c| c.raw("license_plans", json!([]), Duration::from_secs(60)), |app, res| {
            let plans = res.ok().map(|a| parse_plans(a.get("data").unwrap_or(&Value::Null))).filter(|p| !p.is_empty()).unwrap_or_else(fallback_plans);
            let ui = app.ui();
            let p = ui.global::<ServerPanel>();
            let current = p.get_licence().iter().find(|f| f.label == tr("Tarif", "Тариф", "Plan")).map(|f| f.value.to_lowercase()).unwrap_or_default();
            let active = p.get_licence_active();
            let rows: Vec<PlanRow> = plans
                .iter()
                .map(|pl| PlanRow {
                    name: pl.name.clone().into(),
                    price: pl.price.clone().into(),
                    note: pl.note.clone().into(),
                    current: active && (pl.name.to_lowercase() == current || pl.id.to_lowercase() == current),
                })
                .collect();
            let picked = rows.iter().position(|r| r.current).map_or(-1, |i| i as i32);
            app.server.borrow_mut().plans = plans.iter().zip(&rows).map(|(pl, r)| (pl.id.clone(), r.current)).collect();
            p.set_plans(ModelRc::new(VecModel::from(rows)));
            p.set_plan(picked);
        });
    }

    fn picked_plan(&self) -> Option<String> {
        let i = self.ui().global::<ServerPanel>().get_plan();
        self.server.borrow().plans.get(usize::try_from(i).ok()?).map(|(id, _)| id.clone())
    }

    fn register_licence(self: &Rc<Self>, email: &str) {
        let email = email.trim().to_string();
        if !email.contains('@') {
            self.toast(&tr("Egasining emailini yozing", "Укажите email владельца", "Type the owner's email"), "bad");
            return;
        }
        let Some(plan) = self.picked_plan() else {
            self.toast(&tr("Tarifni tanlang", "Выберите тариф", "Pick a plan"), "bad");
            return;
        };
        self.control("register", Lane::EngineLong, move |c| c.raw("license_register", json!([email, plan]), Duration::from_secs(60)), |app, res| {
            match res {
                Ok(a) if a.get("ok").and_then(Value::as_bool) != Some(false) => {
                    app.toast(&tr("Kassa roʻyxatdan oʻtkazildi", "Касса зарегистрирована", "The till is registered"), "good")
                }
                Ok(a) => app.toast(&alpha_pos_api::control::error_text(&a, "license_register"), "bad"),
                Err(e) => app.control_failed(&e),
            }
            app.reload(22);
        });
    }

    fn change_plan(self: &Rc<Self>) {
        let Some(plan) = self.picked_plan() else { return };
        self.control("plan", Lane::EngineLong, move |c| c.raw("license_plan_change", json!([plan, ""]), Duration::from_secs(60)), |app, res| {
            match res {
                Ok(a) if a.get("ok").and_then(Value::as_bool) != Some(false) => app.toast(
                    &tr("Soʻrov yuborildi: Alpha POS tarifni almashtiradi", "Запрос отправлен: Alpha POS сменит тариф", "Request sent: Alpha POS switches the plan"),
                    "good",
                ),
                Ok(a) => app.toast(&alpha_pos_api::control::error_text(&a, "license_plan_change"), "bad"),
                Err(e) => app.control_failed(&e),
            }
            app.reload(22);
        });
    }

    // --- Backups -----------------------------------------------------------------

    fn load_backups(self: &Rc<Self>) {
        self.control("", Lane::Engine, |c| c.call("db_backups", json!([])), |app, res| {
            let Ok(answer) = res else { return };
            let rows: Vec<&Value> = answer.get("backups").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
            let ui = app.ui();
            let p = ui.global::<ServerPanel>();
            p.set_backups(ModelRc::new(VecModel::from(
                rows.iter().map(|b| BackupRow { name: text(b, "/name").into(), when: when(&text(b, "/modified")).into(), size: size(int(b, "/bytes")).into() }).collect::<Vec<_>>(),
            )));
            app.server.borrow_mut().backups = rows.iter().map(|b| text(b, "/path")).collect();
            let folder = Some(text(&answer, "/desktop_folder")).filter(|f| !f.is_empty()).unwrap_or_else(|| text(&answer, "/folder"));
            p.set_backup_folder(if folder.is_empty() { SharedString::new() } else { format!("{} {folder}", tr("Nusxalar papkasi:", "Папка копий:", "Backups are kept in")).into() });
        });
    }

    fn backup_now(self: &Rc<Self>) {
        log::info!("database backup asked for in Settings → Server control");
        self.control("backup", Lane::EngineLong, |c| c.call("db_backup", json!([])), |app, res| {
            match res {
                Ok(a) => {
                    let path = Some(text(&a, "/desktop_path")).filter(|p| !p.is_empty()).unwrap_or_else(|| text(&a, "/path"));
                    app.toast(&format!("{} {path}", tr("Nusxa olindi:", "Копия сделана:", "Backed up:")), "good");
                }
                Err(e) => app.control_failed(&e),
            }
            app.load_backups();
        });
    }

    // --- Updates -----------------------------------------------------------------

    fn load_engine_update(self: &Rc<Self>) {
        self.control("", Lane::Engine, |c| c.call("update_status", json!([])), |app, res| {
            if let Ok(answer) = res {
                app.render_engine_update(&answer);
            }
        });
    }

    /// Shows the server's update state; true while one installs.
    fn render_engine_update(&self, u: &Value) -> bool {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let version = text(u, "/version");
        let available = text(u, "/available");
        let mut rows = vec![fact(tr("Versiya", "Версия", "Version"), if version.is_empty() { "—".to_string() } else { format!("v{version}") }, "")];
        let url = text(u, "/update_url");
        rows.push(fact(tr("Yangilanish manzili", "Адрес обновлений", "Update address"), if url.is_empty() { tr("yoʻq", "нет", "none").to_string() } else { url }, if truthy(u, "/enabled") { "" } else { "warn" }));
        let checked = text(u, "/last_check_at");
        let error = text(u, "/last_check_error");
        rows.push(fact(tr("Oxirgi tekshiruv", "Последняя проверка", "Last check"), if checked.is_empty() { tr("hali yoʻq", "ещё не было", "never").to_string() } else { when(&checked) }, ""));
        if !error.is_empty() {
            rows.push(fact(tr("Xato", "Ошибка", "Error"), error, "bad"));
        }
        let updated = text(u, "/last_update_at");
        if !updated.is_empty() {
            rows.push(fact(tr("Oxirgi yangilanish", "Последнее обновление", "Last update"), format!("{} · v{}", when(&updated), text(u, "/last_update_version")), ""));
        }
        p.set_engine_update(ModelRc::new(VecModel::from(rows)));
        let newer = !available.is_empty() && available != version;
        p.set_engine_available(if newer { format!("v{available}").into() } else { SharedString::new() });
        let active = truthy(u, "/active") || truthy(u, "/pending");
        p.set_engine_updating(active);
        p.set_engine_progress((int(u, "/progress") as f32 / 100.0).clamp(0.0, 1.0));
        p.set_engine_update_note(
            if active {
                Some(text(u, "/message")).filter(|m| !m.is_empty()).unwrap_or_else(|| text(u, "/phase"))
            } else if newer {
                format!("{} v{available}", tr("Yangi versiya bor:", "Есть новая версия:", "A new version is out:"))
            } else if !version.is_empty() && checked_ok(u) {
                tr("Bu soʻnggi versiya", "Это последняя версия", "This is the latest version").to_string()
            } else {
                String::new()
            }
            .into(),
        );
        active
    }

    fn check_engine_update(self: &Rc<Self>) {
        self.control("engine-check", Lane::EngineLong, |c| c.call("check_updates_only", json!([])), |app, res| match res {
            Ok(a) => {
                app.render_engine_update(&a);
                app.load_engine_update();
            }
            Err(e) => app.control_failed(&e),
        });
    }

    fn install_engine_update(self: &Rc<Self>) {
        log::info!("till server update asked for in Settings → Server control");
        self.control("engine-install", Lane::EngineLong, |c| c.call("check_updates_now", json!([])), |app, res| match res {
            Ok(a) => {
                app.render_engine_update(&a);
                // The server restarts by itself at the end: the start-up
                // screen covers it, the watch does not start it meanwhile.
                app.watch(Duration::from_secs(2), |app| {
                    app.control("", Lane::Engine, |c| c.call("update_status", json!([])), |app, res| match res {
                        Ok(u) => {
                            if !app.render_engine_update(&u) {
                                app.server.borrow().poll.stop();
                            }
                        }
                        Err(e) if e.is_down() => {
                            app.server.borrow().poll.stop();
                            app.engine_restarting();
                        }
                        Err(_) => {}
                    });
                });
            }
            Err(e) => app.control_failed(&e),
        });
    }

    // --- Support -----------------------------------------------------------------

    fn load_support(self: &Rc<Self>) {
        self.control(
            "",
            Lane::Engine,
            |c| {
                let tunnel = c.call("support_tunnel_status", json!([]))?;
                let info = c.call("engine_info", json!([])).unwrap_or(Value::Null);
                Ok((tunnel, info))
            },
            |app, res| {
                let Ok((tunnel, info)) = res else { return };
                app.render_tunnel(&tunnel);
                let ui = app.ui();
                let p = ui.global::<ServerPanel>();
                let s = app.settings.borrow();
                let state = engine::read_state().unwrap_or_default();
                let server_version = Some(text(&info, "/version")).filter(|v| !v.is_empty()).unwrap_or(state.version);
                let mut ids = vec![
                    fact(tr("Kassa dasturi", "Программа кассы", "Till app"), format!("v{}", env!("CARGO_PKG_VERSION")), ""),
                    fact(tr("Kassa serveri", "Сервер кассы", "Till server"), if server_version.is_empty() { "—".into() } else { format!("v{server_version}") }, ""),
                    fact(tr("Kompyuter ID", "ID компьютера", "This computer's ID"), s.device_id.clone(), ""),
                ];
                if let Some(ip) = alpha_pos_api::discovery::primary_ipv4() {
                    ids.push(fact(tr("Tarmoqdagi manzil", "Адрес в сети", "Network address"), ip.to_string(), ""));
                }
                ids.push(fact(tr("Server maʼlumotlari", "Данные сервера", "Server data"), engine::data_dir().display().to_string(), ""));
                ids.push(fact(tr("Kassa sozlamalari", "Настройки кассы", "Till settings"), crate::config::path().display().to_string(), ""));
                p.set_ids(ModelRc::new(VecModel::from(ids)));
            },
        );
    }

    fn render_tunnel(&self, t: &Value) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let on = truthy(t, "/enabled");
        p.set_tunnel_on(on);
        let ready = truthy(t, "/ready");
        let mut rows = vec![fact(
            tr("Holat", "Состояние", "State"),
            if !on {
                tr("oʻchiq", "выключено", "off")
            } else if ready {
                tr("ulangan — yordam kirishi mumkin", "подключено — поддержка может войти", "connected: support can reach it")
            } else {
                tr("ulanmoqda…", "подключается…", "connecting…")
            },
            if !on { "" } else if ready { "ok" } else { "warn" },
        )];
        if on {
            let db = Some(text(t, "/db_label")).filter(|v| !v.is_empty()).unwrap_or_else(|| text(t, "/db_status"));
            let api = Some(text(t, "/backend_label")).filter(|v| !v.is_empty()).unwrap_or_else(|| text(t, "/backend_status"));
            if !db.is_empty() {
                rows.push(fact(tr("Maʼlumotlar bazasi", "База данных", "Database"), db, if truthy(t, "/db_ready") { "ok" } else { "warn" }));
            }
            if !api.is_empty() {
                rows.push(fact(tr("Server", "Сервер", "Server"), api, if truthy(t, "/backend_ready") { "ok" } else { "warn" }));
            }
            let host = text(t, "/relay_host");
            if !host.is_empty() {
                rows.push(fact(tr("Yordam serveri", "Сервер поддержки", "Support relay"), host, ""));
            }
            let error = [text(t, "/configuration_error"), text(t, "/last_error"), if ready { String::new() } else { text(t, "/last_probe_error") }].into_iter().find(|e| !e.is_empty());
            if let Some(e) = error {
                rows.push(fact(tr("Xato", "Ошибка", "Error"), e, "bad"));
            }
        }
        p.set_tunnel(ModelRc::new(VecModel::from(rows)));
    }

    fn set_tunnel(self: &Rc<Self>, on: bool) {
        log::info!("remote support tunnel switched {} in Settings → Server control", if on { "on" } else { "off" });
        self.control("tunnel", Lane::Engine, move |c| c.call("set_support_tunnel_enabled", json!([on])), |app, res| match res {
            Ok(t) => app.render_tunnel(&t),
            Err(e) => {
                app.control_failed(&e);
                app.reload(25);
            }
        });
    }

    // --- Logs --------------------------------------------------------------------

    fn load_logs(self: &Rc<Self>) {
        let source = if self.ui().global::<ServerPanel>().get_log_source() == 1 { "error" } else { "app" };
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if !p.get_busy().is_empty() {
            return;
        }
        p.set_busy("logs".into());
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Engine,
            move || match engine::control().map(|c| c.call("app_logs", json!([source, 600]))) {
                Some(Ok(answer)) => {
                    let entries: Vec<Value> = answer.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
                    (true, entries, Vec::new())
                }
                // The server does not answer: its log files, read directly.
                _ => (false, Vec::new(), engine::log_tail(300)),
            },
            move |(asked, entries, lines)| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let p = ui.global::<ServerPanel>();
                if p.get_busy() == "logs" {
                    p.set_busy(SharedString::new());
                }
                let lines: Vec<LogLine> = if asked { entries.iter().map(entry_line).collect() } else { lines.iter().map(|l| plain_line(l)).collect() };
                app.server.borrow_mut().logs = lines;
                p.set_log_picked(-1);
                app.render_logs();
                if !asked {
                    p.set_log_counts(format!("{} {}", tr("Kassa serveri javob bermayapti — fayldan:", "Сервер кассы не отвечает — из файла:", "The till server does not answer; from its file:"), engine::logs_dir().display()).into());
                }
            },
        );
    }

    fn render_logs(&self) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        let level = p.get_log_level();
        let s = self.server.borrow();
        let count = |k: &str| s.logs.iter().filter(|l| l.kind == k).count();
        let shown: Vec<LogLine> = s
            .logs
            .iter()
            .rev()
            .filter(|l| match level {
                1 => l.kind == "error",
                2 => l.kind == "warning",
                3 => l.kind == "info",
                _ => true,
            })
            .take(300)
            .cloned()
            .collect();
        p.set_log_counts(
            format!(
                "{} {} · {} {} · {} {}",
                s.logs.len(),
                tr("qator", "строк", "lines"),
                count("error"),
                tr("xato", "ошибок", "errors"),
                count("warning"),
                tr("ogohlantirish", "предупреждений", "warnings")
            )
            .into(),
        );
        p.set_logs(ModelRc::new(VecModel::from(shown)));
    }

    /// Copies the server's and the till's logs into a new folder on the
    /// desktop or a USB drive, for support.
    fn export_logs(self: &Rc<Self>, place: usize) {
        let Some(base) = self.server.borrow().places.get(place).cloned() else { return };
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if !p.get_busy().is_empty() {
            return;
        }
        p.set_busy("export".into());
        let stamp = alpha_pos_core::time::stamp(alpha_pos_core::time::now()).replace([':', ' '], "-").replace('.', "-");
        let device = self.settings.borrow().device_id.clone();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Slow,
            move || -> Result<PathBuf, String> {
                let dir = base.join(format!("AlphaPOS-logs-{stamp}"));
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                let mut copied = 0u64;
                let server = dir.join("till-server");
                if let Ok(entries) = std::fs::read_dir(engine::logs_dir()) {
                    let _ = std::fs::create_dir_all(&server);
                    for e in entries.flatten() {
                        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                        if e.path().is_file() && copied + size < 300 * 1024 * 1024 {
                            if std::fs::copy(e.path(), server.join(e.file_name())).is_ok() {
                                copied += size;
                            }
                        }
                    }
                }
                let till = dir.join("till");
                let _ = std::fs::create_dir_all(&till);
                let log = crate::logfile::path();
                if let Some(folder) = log.parent()
                    && let Ok(entries) = std::fs::read_dir(folder)
                {
                    for e in entries.flatten() {
                        let _ = std::fs::copy(e.path(), till.join(e.file_name()));
                    }
                }
                let about = format!(
                    "Alpha POS till v{}\nthis computer: {device}\nserver data: {}\nengine.json: {}\n",
                    env!("CARGO_PKG_VERSION"),
                    engine::data_dir().display(),
                    std::fs::read_to_string(engine::state_path()).unwrap_or_else(|_| "(none)".into())
                );
                std::fs::write(dir.join("about.txt"), about).map_err(|e| e.to_string())?;
                Ok(dir)
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let p = ui.global::<ServerPanel>();
                if p.get_busy() == "export" {
                    p.set_busy(SharedString::new());
                }
                match res {
                    Ok(dir) => {
                        log::info!("logs copied to {}", dir.display());
                        app.toast(&format!("{} {}", tr("Nusxalandi:", "Скопировано:", "Copied to"), dir.display()), "good");
                    }
                    Err(e) => app.toast(&format!("{} ({e})", tr("Nusxalab boʻlmadi", "Не удалось скопировать", "Could not copy")), "bad"),
                }
            },
        );
    }

    // --- Fiscal ------------------------------------------------------------------

    fn load_fiscal(self: &Rc<Self>) {
        self.control("", Lane::Engine, |c| c.call("fiscal_status", json!([])), |app, res| {
            let Ok(a) = res else { return };
            let f = a.get("fiscal").cloned().unwrap_or(Value::Null);
            let mode = Some(text(&f, "/mode")).filter(|m| !m.is_empty()).unwrap_or_else(|| text(&f, "/config/mode"));
            let ui = app.ui();
            let p = ui.global::<ServerPanel>();
            p.set_fiscal_mode(FISCAL_MODES.iter().position(|m| *m == mode).unwrap_or(0) as i32);
            let provider = Some(text(&f, "/provider")).filter(|m| !m.is_empty()).unwrap_or_else(|| text(&f, "/config/provider"));
            let failed = int(&f, "/failed");
            p.set_fiscal(ModelRc::new(VecModel::from(vec![
                fact(tr("Provayder", "Провайдер", "Provider"), if provider.is_empty() { "—".into() } else { provider }, ""),
                fact(tr("Tasdiqlangan", "Подтверждено", "Confirmed"), int(&f, "/confirmed").to_string(), ""),
                fact(tr("Xato bilan", "С ошибкой", "Failed"), failed.to_string(), if failed > 0 { "warn" } else { "" }),
            ])));
        });
    }

    fn set_fiscal_mode(self: &Rc<Self>, mode: &'static str) {
        log::info!("fiscal mode set to {mode} in Settings → Server control");
        self.control("fiscal", Lane::Engine, move |c| c.call("fiscal_set_mode", json!([mode])), |app, res| {
            match res {
                Ok(_) => app.toast(&tr("Fiskal rejim saqlandi", "Режим фискализации сохранён", "Fiscal mode saved"), "good"),
                Err(e) => app.control_failed(&e),
            }
            app.reload(27);
        });
    }

    // --- Owner audit bot ------------------------------------------------------------

    fn load_audit(self: &Rc<Self>) {
        self.control("", Lane::Engine, |c| c.call("local_telegram_audit_status", json!([])), |app, res| {
            if let Ok(a) = res {
                app.render_audit(&a);
            }
        });
    }

    fn render_audit(&self, a: &Value) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        p.set_audit_on(truthy(a, "/enabled"));
        p.set_audit_recorded(a.get("order_recorded").and_then(Value::as_bool).unwrap_or(true));
        p.set_audit_paid(a.get("order_paid").and_then(Value::as_bool).unwrap_or(true));
        p.set_audit_shift(a.get("shift_reports").and_then(Value::as_bool).unwrap_or(true));
        p.set_audit_format(i32::from(text(a, "/report_format").eq_ignore_ascii_case("MD")));
        p.set_audit_token_set(truthy(a, "/token_configured"));
        let chats: Vec<String> = a.get("chat_ids").and_then(Value::as_array).map(|c| c.iter().filter_map(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string()))).collect()).unwrap_or_default();
        p.set_audit_chats(chats.join(", ").into());
        let state = text(a, "/configuration_state");
        let mut rows = vec![fact(
            tr("Holat", "Состояние", "State"),
            match state.as_str() {
                "ready" => tr("tayyor", "готов", "ready"),
                "disabled" | "" => tr("oʻchiq", "выключен", "off"),
                _ => tr("sozlanmagan: token va chatlarni yozing", "не настроен: укажите токен и чаты", "not set up: type the token and the chats"),
            },
            match state.as_str() {
                "ready" => "ok",
                "disabled" | "" => "",
                _ => "warn",
            },
        )];
        rows.push(fact(tr("Yuborilishini kutmoqda", "Ждут отправки", "Waiting to be sent"), int(a, "/pending_count").to_string(), ""));
        let retrying = int(a, "/retrying_count");
        rows.push(fact(tr("Qayta urinilmoqda", "Повторяются", "Being retried"), retrying.to_string(), if retrying > 0 { "warn" } else { "" }));
        let sent = text(a, "/last_sent_at");
        rows.push(fact(tr("Oxirgi yuborilgan", "Последняя отправка", "Last sent"), if sent.is_empty() { tr("hali yoʻq", "ещё не было", "never").to_string() } else { when(&sent) }, ""));
        let error = text(a, "/last_error");
        if !error.is_empty() {
            rows.push(fact(tr("Xato", "Ошибка", "Error"), error, "bad"));
        }
        p.set_audit(ModelRc::new(VecModel::from(rows)));
    }

    fn save_audit(self: &Rc<Self>, values: Value) {
        self.control("audit", Lane::Engine, move |c| c.call("save_local_telegram_audit", json!([values])), |app, res| match res {
            Ok(a) => {
                app.render_audit(&a);
                app.toast(&tr("Saqlandi", "Сохранено", "Saved"), "good");
            }
            Err(e) => {
                app.control_failed(&e);
                app.reload(28);
            }
        });
    }

    // --- Advanced ----------------------------------------------------------------

    fn load_config(self: &Rc<Self>) {
        self.control("config", Lane::Engine, |c| c.call("get_config", json!([])), |app, res| {
            let Ok(a) = res else { return };
            let mut rows: Vec<(String, String)> =
                a.get("config").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect()).unwrap_or_default();
            rows.sort_by(|(a, _), (b, _)| group_of(a).0.cmp(&group_of(b).0).then(a.cmp(b)));
            let secrets: HashSet<String> = a.get("secret_keys").and_then(Value::as_array).map(|k| k.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            {
                let mut s = app.server.borrow_mut();
                s.config = rows;
                s.secrets = secrets;
                s.draft.clear();
            }
            app.render_config();
        });
    }

    fn render_config(&self) {
        let s = self.server.borrow();
        let mut last = u8::MAX;
        let rows: Vec<ConfigRow> = s
            .config
            .iter()
            .map(|(key, value)| {
                let (group, title) = group_of(key);
                let first = group != last;
                last = group;
                let draft = s.draft.get(key);
                let shown = draft.cloned().unwrap_or_else(|| if s.secrets.contains(key) && value == MASK { String::new() } else { value.clone() });
                let choices = choices_of(key);
                ConfigRow {
                    group: if first { title } else { SharedString::new() },
                    key: key.as_str().into(),
                    value: shown.clone().into(),
                    secret: s.secrets.contains(key),
                    choices: ModelRc::new(VecModel::from(choices.iter().map(|c| SharedString::from(*c)).collect::<Vec<_>>())),
                    choice: choices.iter().position(|c| c.eq_ignore_ascii_case(&shown)).map_or(-1, |i| i as i32),
                    changed: draft.is_some(),
                }
            })
            .collect();
        let changed = s.draft.len() as i32;
        drop(s);
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        p.set_config(ModelRc::new(VecModel::from(rows)));
        p.set_config_changed(changed);
    }

    fn edit_config(&self, key: &str, value: &str) {
        {
            let mut s = self.server.borrow_mut();
            let Some(old) = s.config.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()) else { return };
            let secret_unchanged = s.secrets.contains(key) && value.is_empty();
            if value == old || secret_unchanged {
                s.draft.remove(key);
            } else {
                s.draft.insert(key.to_string(), value.to_string());
            }
        }
        self.render_config();
    }

    fn save_config(self: &Rc<Self>) {
        let values: Map<String, Value> = self.server.borrow().draft.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        if values.is_empty() {
            return;
        }
        log::info!("server settings changed in Settings → Server control: {}", values.keys().cloned().collect::<Vec<_>>().join(", "));
        self.save_config_now("save-config", Value::Object(values), tr("Saqlandi", "Сохранено", "Saved"), -1);
        self.server.borrow_mut().draft.clear();
        let weak = Rc::downgrade(self);
        slint::Timer::single_shot(Duration::from_millis(800), move || {
            if let Some(app) = weak.upgrade() {
                app.load_config();
            }
        });
    }

    fn show_admin(self: &Rc<Self>) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if p.get_admin_shown() {
            p.set_admin_shown(false);
            return;
        }
        if let Some((email, password)) = self.server.borrow().admin.clone() {
            p.set_admin_email(email.into());
            p.set_admin_password(password.into());
            p.set_admin_shown(true);
            return;
        }
        self.control("admin", Lane::Engine, |c| c.call("admin_credentials", json!([])), |app, res| {
            let Ok(a) = res else { return };
            let (email, password) = (text(&a, "/email"), text(&a, "/password"));
            let ui = app.ui();
            let p = ui.global::<ServerPanel>();
            p.set_admin_email(if email.is_empty() { "—".into() } else { email.clone().into() });
            p.set_admin_password(if password.is_empty() { "—".into() } else { password.clone().into() });
            p.set_admin_shown(true);
            app.server.borrow_mut().admin = Some((email, password));
        });
    }

    // --- The server program --------------------------------------------------------

    fn server_start_engine(self: &Rc<Self>) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        p.set_busy("start".into());
        self.engine.borrow_mut().stopped_by_hand = false;
        log::info!("the till server started by hand in Settings → Server control");
        match engine::start_headless() {
            Ok(_) => {
                self.engine_overlay(true);
                self.start_engine_watch();
            }
            Err(e) => self.toast(&format!("{} ({e})", tr("Kassa serverini ishga tushirib boʻlmadi.", "Не удалось запустить сервер кассы.", "The till server could not be started.")), "bad"),
        }
        let weak = Rc::downgrade(self);
        slint::Timer::single_shot(Duration::from_secs(3), move || {
            if let Some(app) = weak.upgrade() {
                app.ui().global::<ServerPanel>().set_busy(SharedString::new());
            }
        });
    }

    /// Runs an action once its question was answered yes.
    fn run(self: &Rc<Self>, act: Act) {
        log::info!("Settings → Server control: {act:?} confirmed");
        match act {
            Act::Restore(path) => self.control("restore", Lane::EngineLong, move |c| c.call("db_restore", json!([path, true])), |app, res| match res {
                Ok(a) => {
                    let safety = Some(text(&a, "/safety_desktop_path")).filter(|p| !p.is_empty()).unwrap_or_else(|| text(&a, "/safety_backup"));
                    app.toast(&format!("{} {safety}", tr("Tiklandi. Bugungi maʼlumotlar nusxasi:", "Восстановлено. Копия сегодняшних данных:", "Restored. A copy of today's data:")), "good");
                    // The restored data has its own sessions: sign in again.
                    app.signed_out();
                    app.check_server();
                }
                Err(e) => app.control_failed(&e),
            }),
            Act::Stop => self.control("stop", Lane::Engine, |c| c.call("engine_shutdown", json!(["stopped in Settings on the till"])), |app, res| match res {
                Ok(_) => {
                    app.engine.borrow_mut().stopped_by_hand = true;
                    app.toast(&tr("Kassa serveri toʻxtatildi", "Сервер кассы остановлен", "The till server is stopped"), "");
                    app.ui().global::<ServerPanel>().set_reachable(false);
                    let weak = Rc::downgrade(app);
                    slint::Timer::single_shot(Duration::from_secs(2), move || {
                        if let Some(app) = weak.upgrade() {
                            app.server_down(&ControlError::Down(String::new()));
                        }
                    });
                }
                Err(e) => app.control_failed(&e),
            }),
            Act::Restart => self.control("restart", Lane::Engine, |c| c.call("engine_restart", json!(["restarted in Settings on the till"])), |app, res| match res {
                Ok(_) => app.engine_restarting(),
                Err(e) => app.control_failed(&e),
            }),
            Act::Flush => self.control("flush", Lane::EngineLong, |c| c.call("flush_database", json!([true])), |app, res| match res {
                Ok(a) => {
                    app.toast(&text(&a, "/message"), "good");
                    app.signed_out();
                    app.check_server();
                }
                Err(e) => app.control_failed(&e),
            }),
            Act::Reset => self.control(
                "reset",
                Lane::EngineLong,
                |c| {
                    let answer = c.call("factory_reset", json!([true]))?;
                    // A server wiped clean starts again from new.
                    let _ = c.call("engine_restart", json!(["factory reset from the till"]));
                    Ok(answer)
                },
                |app, res| match res {
                    Ok(_) => {
                        app.toast(&tr("Hammasi oʻchirildi: serverni qaytadan sozlang", "Всё удалено: настройте сервер заново", "Everything was deleted: set the server up again"), "");
                        app.signed_out();
                        app.engine_restarting();
                        app.reopen_wizard_main();
                    }
                    Err(e) => app.control_failed(&e),
                },
            ),
            Act::Deactivate => self.control("deactivate", Lane::Engine, |c| c.call("license_deactivate", json!([])), |app, res| {
                match res {
                    Ok(_) => app.toast(&tr("Litsenziya oʻchirildi", "Лицензия отключена", "The licence is deactivated"), ""),
                    Err(e) => app.control_failed(&e),
                }
                app.reload(22);
            }),
            Act::FullPull => self.control("replay", Lane::EngineLong, |c| c.raw("cloud_force_pull", json!([]), Duration::from_secs(120)), |app, res| {
                match res {
                    Ok(a) if a.get("ok").and_then(Value::as_bool) == Some(true) => app.toast(&tr("Hammasi qaytadan olindi", "Всё получено заново", "Everything was fetched again"), "good"),
                    Ok(a) if truthy(&a, "/replay_requested") => app.toast(
                        &tr("Soʻrov saqlandi: server bulut javob berishi bilan hammasini oladi", "Запрос сохранён: сервер получит всё, как только облако ответит", "Saved: the server fetches everything once the cloud answers"),
                        "",
                    ),
                    Ok(a) => app.toast(&alpha_pos_api::control::error_text(&a, "cloud_force_pull"), "bad"),
                    Err(e) => app.control_failed(&e),
                }
                app.reload(21);
            }),
            Act::FiscalLive => self.set_fiscal_mode("live"),
            Act::EngineUpdate => self.install_engine_update(),
        }
    }

    /// Repeats `tick` every `every` until it stops the timer itself.
    fn watch(self: &Rc<Self>, every: Duration, tick: impl Fn(&Rc<App>) + 'static) {
        let weak = Rc::downgrade(self);
        self.server.borrow().poll.start(TimerMode::Repeated, every, move || {
            if let Some(app) = weak.upgrade() {
                tick(&app);
            }
        });
    }

    // --- Questions -------------------------------------------------------------------

    fn ask(&self, act: Act, title: SharedString, text: SharedString, yes: SharedString) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        self.server.borrow_mut().pending = Some(act);
        p.set_ask_title(title);
        p.set_ask_text(text);
        p.set_ask_yes(yes);
        p.set_ask_open(true);
    }

    fn ask_answer(self: &Rc<Self>, yes: bool) {
        self.ui().global::<ServerPanel>().set_ask_open(false);
        let act = self.server.borrow_mut().pending.take();
        match act {
            Some(act) if yes => self.run(act),
            // A Live fiscal switch that was not confirmed goes back.
            Some(Act::FiscalLive) => self.reload(27),
            _ => {}
        }
    }

    fn danger(&self, act: Act, title: SharedString, text: SharedString, word: &str, yes: SharedString) {
        if !self.can_manage() {
            return;
        }
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        {
            let mut s = self.server.borrow_mut();
            s.pending = Some(act);
            s.pin.clear();
        }
        p.set_danger_title(title);
        p.set_danger_text(text);
        p.set_danger_word(word.into());
        p.set_danger_yes(yes);
        p.set_danger_stage(0);
        p.set_danger_pin(0);
        p.set_danger_error(SharedString::new());
        p.set_danger_ready(false);
        p.set_danger_open(true);
        // The word is Latin: the keyboard opens on Latin letters.
        let k = ui.global::<Keyboard>();
        if !matches!(k.get_layout(), 0 | 3 | 4) {
            k.set_layout(0);
        }
    }

    fn danger_typed(&self, typed: &str) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if p.get_danger_stage() != 0 {
            return;
        }
        let word = p.get_danger_word();
        p.set_danger_ready(typed.trim().eq_ignore_ascii_case(word.as_str()));
        p.set_danger_error(SharedString::new());
    }

    fn danger_digit(&self, d: &str) {
        let max = self.settings.borrow().pin_length.clamp(4, 6) as usize;
        {
            let mut s = self.server.borrow_mut();
            if s.pin.len() < max {
                s.pin.push_str(d);
            }
        }
        self.ui().global::<ServerPanel>().set_danger_error(SharedString::new());
        self.render_pin();
    }

    fn render_pin(&self) {
        let len = self.server.borrow().pin.len();
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        p.set_danger_pin(len as i32);
        if p.get_danger_stage() == 1 {
            p.set_danger_ready(len >= 4);
        }
    }

    fn danger_confirm(self: &Rc<Self>) {
        let ui = self.ui();
        let p = ui.global::<ServerPanel>();
        if !p.get_danger_ready() {
            return;
        }
        if p.get_danger_stage() == 0 {
            // The word is right: now the PIN, on the keypad.
            p.set_danger_stage(1);
            p.set_danger_ready(false);
            ui.global::<Keyboard>().set_focused(false);
            return;
        }
        let pin = std::mem::take(&mut self.server.borrow_mut().pin);
        if !self.pin_matches(&pin) {
            log::warn!("Settings → Server control: a wrong PIN for a dangerous action");
            p.set_danger_error(tr("PIN notoʻgʻri", "Неверный PIN", "Wrong PIN"));
            self.render_pin();
            return;
        }
        let act = self.server.borrow_mut().pending.take();
        self.danger_close();
        if let Some(act) = act {
            self.run(act);
        }
    }

    fn danger_close(&self) {
        let ui = self.ui();
        ui.global::<ServerPanel>().set_danger_open(false);
        ui.global::<Keyboard>().set_focused(false);
        let mut s = self.server.borrow_mut();
        s.pin.clear();
        if !matches!(s.pending, None) && !ui.global::<ServerPanel>().get_ask_open() {
            s.pending = None;
        }
    }
}

fn checked_ok(u: &Value) -> bool {
    u.get("last_check_ok").and_then(Value::as_bool).unwrap_or(false)
}

/// The sync queue as facts (Status and Cloud sync).
fn queue_facts(sync: &Value, dead: &Value) -> Vec<Fact> {
    let s = sync.get("sync").cloned().unwrap_or(Value::Null);
    if s.is_null() {
        return vec![fact(tr("Sinxronlash", "Синхронизация", "Sync"), tr("maʼlumot yoʻq", "нет данных", "no answer"), "warn")];
    }
    let enabled = truthy(&s, "/enabled");
    let mut rows = vec![fact(
        tr("Sinxronlash", "Синхронизация", "Sync"),
        if !enabled {
            tr("oʻchiq", "выключена", "off")
        } else if truthy(&s, "/is_online") {
            tr("ulangan", "на связи", "online")
        } else {
            tr("bulut javob bermayapti", "облако не отвечает", "the cloud does not answer")
        },
        if !enabled { "" } else if truthy(&s, "/is_online") { "ok" } else { "warn" },
    )];
    let pending = int(&s, "/pending_count");
    rows.push(fact(tr("Yuborilishini kutmoqda", "Ждут отправки", "Waiting to be sent"), pending.to_string(), if pending > 500 { "warn" } else { "" }));
    let failed = int(&s, "/failed_count");
    if failed > 0 {
        rows.push(fact(tr("Xato bilan", "С ошибкой", "Failed"), failed.to_string(), "warn"));
    }
    let stuck = dead.get("total").and_then(Value::as_i64).unwrap_or_else(|| int(&s, "/dead_letter_count"));
    let models: Vec<String> = dead.get("by_model").and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| format!("{k} {}", v.as_i64().unwrap_or(0))).collect()).unwrap_or_default();
    rows.push(fact(
        tr("Tiqilib qolgan", "Застряли", "Stuck"),
        if models.is_empty() { stuck.to_string() } else { format!("{stuck} ({})", models.join(", ")) },
        if stuck > 0 { "bad" } else { "ok" },
    ));
    rows.push(fact(tr("Oxirgi yuborish", "Последняя отправка", "Last sent"), when(&text(&s, "/last_sync")), ""));
    rows.push(fact(tr("Oxirgi olish", "Последнее получение", "Last fetched"), when(&text(&s, "/last_pull_at")), ""));
    let close = s.get("shift_close").cloned().unwrap_or(Value::Null);
    if !close.is_null() && !truthy(&close, "/clear") {
        rows.push(fact(tr("Smena yopilishi", "Закрытие смены", "Shift close"), Some(text(&close, "/message")).filter(|m| !m.is_empty()).unwrap_or_else(|| text(&close, "/state")), "warn"));
    }
    for key in ["/last_error", "/last_pull_error"] {
        let e = text(&s, key);
        if !e.is_empty() {
            rows.push(fact(tr("Xato", "Ошибка", "Error"), e, "bad"));
            break;
        }
    }
    rows
}

pub(super) struct Plan {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) price: String,
    pub(super) note: String,
}

/// Plans as the control center lists them ({plans|results|data: [...]}
/// or a bare list), read as leniently as the server's own panel does.
pub(super) fn parse_plans(data: &Value) -> Vec<Plan> {
    let list = if let Some(a) = data.as_array() {
        a.clone()
    } else {
        ["plans", "results", "data"].iter().find_map(|k| data.get(*k).and_then(Value::as_array).cloned()).unwrap_or_default()
    };
    list.iter()
        .enumerate()
        .filter(|(_, p)| p.is_object())
        .map(|(i, p)| {
            let pick = |keys: &[&str]| keys.iter().map(|k| text(p, &format!("/{k}"))).find(|v| !v.is_empty()).unwrap_or_default();
            let id = Some(pick(&["id", "plan_id", "code", "slug", "name"])).filter(|v| !v.is_empty()).unwrap_or_else(|| i.to_string());
            let name = Some(pick(&["name", "title", "label", "display_name"])).filter(|v| !v.is_empty()).unwrap_or_else(|| id.clone());
            let price = pick(&["price", "price_uzs", "monthly_price", "amount"]);
            let currency = Some(pick(&["currency"])).filter(|v| !v.is_empty()).unwrap_or_else(|| "UZS".into());
            let note = Some(pick(&["description", "desc", "summary"])).filter(|v| !v.is_empty()).unwrap_or_else(|| {
                p.get("features").and_then(Value::as_array).map(|f| f.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" · ")).unwrap_or_default()
            });
            Plan { id, name, price: if price.is_empty() { String::new() } else { format!("{} {currency}", money(&price)) }, note }
        })
        .collect()
}

/// When the control center cannot be reached (prices only come from it).
pub(super) fn fallback_plans() -> Vec<Plan> {
    ["Starter", "Standard", "Pro"].iter().map(|n| Plan { id: n.to_lowercase(), name: (*n).into(), price: String::new(), note: String::new() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes_read_well() {
        assert_eq!(when("2026-12-25T09:14:03+05:00"), "25.12.2026 09:14");
        assert_eq!(when("2026-12-25 09:14:03"), "25.12.2026 09:14");
        assert_eq!(when(""), "—");
        assert_eq!(size(1536), "2 KB");
        assert_eq!(size(5 * 1024 * 1024 + 300_000), "5.3 MB");
    }

    #[test]
    fn amounts_are_grouped() {
        assert_eq!(money("1250000.00"), "1 250 000");
        assert_eq!(money("290000"), "290 000");
        assert_eq!(money("1250.5"), "1 250.50");
        assert_eq!(money("-4500"), "-4 500");
        assert_eq!(money("999"), "999");
        assert_eq!(money("n/a"), "n/a");
    }

    #[test]
    fn plans_are_read_leniently() {
        let plans = parse_plans(&json!({"plans": [
            {"id": 3, "name": "Enterprise", "price": "900000", "currency": "UZS", "features": ["5 tills", "cloud"]},
            {"plan_id": "pro", "title": "Pro"},
        ]}));
        assert_eq!(plans.len(), 2);
        assert_eq!((plans[0].id.as_str(), plans[0].name.as_str(), plans[0].price.as_str(), plans[0].note.as_str()), ("3", "Enterprise", "900 000 UZS", "5 tills · cloud"));
        assert_eq!((plans[1].id.as_str(), plans[1].name.as_str(), plans[1].price.as_str()), ("pro", "Pro", ""));
        assert_eq!(parse_plans(&json!([{"name": "Solo"}]))[0].id, "Solo");
        assert!(parse_plans(&json!({"nothing": 1})).is_empty());
    }

    #[test]
    fn every_server_setting_has_a_group_and_choices_where_it_has_few_values() {
        assert_eq!(group_of("SUPPORT_TUNNEL_HOST").0, 2);
        assert_eq!(group_of("LOCAL_TELEGRAM_AUDIT_BOT_TOKEN").0, 5);
        assert_eq!(group_of("TELEGRAM_CHAT_IDS").0, 4);
        assert_eq!(group_of("FISCAL_TIN").0, 6);
        assert_eq!(group_of("SOMETHING_NEW").0, 7);
        assert_eq!(choices_of("FISCALIZATION_MODE"), ["off", "mock", "sandbox", "live"]);
        assert!(choices_of("CLOUD_SYNC_URL").is_empty());
    }
}
