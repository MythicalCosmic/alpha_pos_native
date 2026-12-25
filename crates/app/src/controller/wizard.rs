//! The first-run wizard: a till with no role yet (a fresh install) asks
//! whether this PC is the main till or a terminal. A main till takes an
//! install code from the control center, which its till server redeems
//! (cloud sync, licence, region) and which may carry the restaurant's brand
//! pack; or it is set up by hand. A terminal finds the main till on the
//! network or takes a typed address. The installer's install.json presets
//! (role, code, address) skip what they answer.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alpha_pos_api::Till;
use alpha_pos_api::control::{self, Control, ControlError};
use alpha_pos_api::discovery::{self, Found};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::App;
use crate::config::Settings;
use crate::engine;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Keyboard, Wizard};

#[derive(Default)]
pub(super) struct WizardState {
    found: Vec<Found>,
    /// The plans the licence step lists (their ids).
    plans: Vec<String>,
    /// A brand pack came with the install code: the till starts again at
    /// the end to put it on.
    brand_applied: bool,
    /// The install code from install.json, applied once the server answers.
    preset_code: Option<String>,
}

/// What redeeming a code did.
struct Applied {
    tenant: String,
    restart: bool,
    brand: Result<bool, String>,
    /// The server was set up before (ALREADY_REGISTERED): nothing changed.
    already: bool,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let w = ui.global::<Wizard>();
    on!(app, w, on_pick_main, |app| app.wizard_main());
    on!(app, w, on_pick_terminal, |app| app.wizard_terminal());
    on!(app, w, on_apply_code, |app, code| app.wizard_apply(&code));
    on!(app, w, on_by_hand, |app| app.wizard_by_hand());
    on!(app, w, on_search, |app| app.wizard_search());
    on!(app, w, on_use_found, |app, i| {
        let url = app.wizard.borrow().found.get(i as usize).map(|f| f.pos_url.clone());
        if let Some(url) = url {
            app.wizard_connect(&url);
        }
    });
    on!(app, w, on_use_address, |app, text| app.wizard_connect(&text));
    on!(app, w, on_back, |app| app.wizard_step(0));
    on!(app, w, on_finish, |app| app.wizard_finish());
    on!(app, w, on_pick_plan, |app, i| app.ui().global::<Wizard>().set_plan(i));
    on!(app, w, on_register, |app, email| app.wizard_register(&email));
    on!(app, w, on_later, |app| app.wizard_later());
    on!(app, w, on_set_up_again, |app| app.reopen_wizard_main());
}

impl App {
    /// A fresh install (no role chosen) or an installer's presets waiting.
    pub(super) fn wants_wizard(&self) -> bool {
        self.settings.borrow().server_role.is_empty() || engine::presets().is_some_and(|p| !p.install_code.is_empty() || !p.role.is_empty())
    }

    pub(super) fn open_wizard(self: &Rc<Self>) {
        let presets = engine::presets().unwrap_or_default();
        log::info!("first-run wizard (presets: role {:?}, code {}, address {:?})", presets.role, !presets.install_code.is_empty(), presets.server_url);
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        w.set_open(true);
        w.set_error(SharedString::new());
        w.set_role_fixed(matches!(presets.role.as_str(), "main" | "terminal"));
        if !presets.install_code.is_empty() {
            self.wizard.borrow_mut().preset_code = Some(presets.install_code.clone());
            w.set_code(presets.install_code.clone().into());
        }
        if !presets.server_url.is_empty() {
            w.set_address(presets.server_url.trim_start_matches("http://").into());
        }
        match presets.role.as_str() {
            "main" => self.wizard_main(),
            "terminal" => {
                self.wizard_terminal();
                if let Some(url) = Settings::normalize_server(&presets.server_url) {
                    self.wizard_connect(&url);
                }
            }
            _ => self.wizard_step(0),
        }
    }

    fn wizard_step(&self, step: i32) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        w.set_step(step);
        w.set_error(SharedString::new());
        w.set_busy(false);
        // The field that had the focus is gone with its step.
        ui.global::<Keyboard>().set_focused(false);
    }

    /// A main till set up again (after a factory reset, or from the licence
    /// screen): straight to the install code.
    pub(super) fn reopen_wizard_main(self: &Rc<Self>) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        w.set_open(true);
        w.set_role_fixed(true);
        w.set_code(SharedString::new());
        log::info!("first-run wizard again, for this main till");
        self.wizard_main();
    }

    fn wizard_main(self: &Rc<Self>) {
        {
            let mut s = self.settings.borrow_mut();
            s.server_role = "main".into();
            s.save();
        }
        let port = self.own_port();
        self.use_own_server(port);
        self.render_role();
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        let present = engine::seen() != engine::Seen::Absent;
        w.set_engine_installed(present);
        w.set_engine_note(if present {
            SharedString::new()
        } else {
            tr(
                "Bu kompyuterda kassa serveri oʻrnatilmagan. Asosiy kassa uchun Alpha POS oʻrnatuvchisini ishga tushiring yoki bu kompyuterni terminal qiling.",
                "На этом компьютере не установлен сервер кассы. Запустите установщик Alpha POS для основной кассы или сделайте этот компьютер терминалом.",
                "The till server is not installed on this computer. Run the Alpha POS setup for a main till, or make this computer a terminal.",
            )
        });
        self.wizard_step(1);
        // The server starts while the code is typed (its control API comes
        // up within seconds, long before its database).
        self.start_engine_watch();
        let code = self.wizard.borrow_mut().preset_code.take();
        if let Some(code) = code
            && present
        {
            self.wizard_apply(&code);
        }
    }

    fn wizard_terminal(self: &Rc<Self>) {
        {
            let mut s = self.settings.borrow_mut();
            s.server_role = "terminal".into();
            s.save();
        }
        self.engine_tick.stop();
        self.render_role();
        self.wizard_step(2);
        self.wizard_search();
    }

    fn wizard_search(self: &Rc<Self>) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        if w.get_searching() {
            return;
        }
        w.set_searching(true);
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Engine,
            || discovery::discover(Duration::from_millis(1800)),
            move |found| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let w = ui.global::<Wizard>();
                w.set_searching(false);
                log::info!("wizard: {} till(s) answered", found.len());
                w.set_found(ModelRc::new(VecModel::from(found.iter().map(super::engine::found_row).collect::<Vec<_>>())));
                app.wizard.borrow_mut().found = found;
            },
        );
    }

    /// A terminal: only an address where a till answers is kept.
    fn wizard_connect(self: &Rc<Self>, text: &str) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        let Some(server) = Settings::normalize_server(text) else {
            w.set_error(tr("Manzil notoʻgʻri", "Неверный адрес", "That address is not valid"));
            return;
        };
        w.set_error(SharedString::new());
        w.set_busy(true);
        w.set_busy_text(tr("Tekshirilmoqda…", "Проверяем…", "Checking…"));
        let device = self.settings.borrow().device_id.clone();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || {
                let till = Till::new(&server, &device);
                till.health().map(|_| (server, till))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let w = ui.global::<Wizard>();
                w.set_busy(false);
                match res {
                    Ok((server, till)) => {
                        log::info!("wizard: this terminal works with {server}");
                        {
                            let mut s = app.settings.borrow_mut();
                            s.server = server.clone();
                            s.server_role = "terminal".into();
                            s.save();
                        }
                        app.set_till(Arc::new(till));
                        ui.global::<crate::Login>().set_server(server.trim_start_matches("http://").into());
                        w.set_done_title(tr("Terminal tayyor", "Терминал готов", "This terminal is ready"));
                        w.set_done_text(
                            format!("{} {}", tr("U asosiy kassa bilan ishlaydi:", "Он работает с основной кассой:", "It works with the main till at"), server.trim_start_matches("http://")).into(),
                        );
                        app.wizard_step(3);
                    }
                    Err(e) => w.set_error(
                        format!("{} ({e})", tr("Bu manzilda Alpha POS kassasi javob bermadi", "По этому адресу касса Alpha POS не ответила", "No Alpha POS till answers at this address")).into(),
                    ),
                }
            },
        );
    }

    /// The install code goes to this PC's till server, which redeems it
    /// with the control center; a brand pack that comes with it is put in
    /// the till's brand folder.
    fn wizard_apply(self: &Rc<Self>, typed: &str) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        let Some(code) = control::normalize_install_code(typed) else {
            w.set_error(tr(
                "Bu oʻrnatish kodi emas: unda 12 ta harf va raqam boʻladi (0, O, 1 va I boʻlmaydi), masalan K7QD-2MHX-9TPA",
                "Это не код установки: в нём 12 букв и цифр (без 0, O, 1 и I), например K7QD-2MHX-9TPA",
                "That is not an install code: it has 12 letters and digits (never 0, O, 1 or I), like K7QD-2MHX-9TPA",
            ));
            return;
        };
        w.set_code(code.clone().into());
        w.set_error(SharedString::new());
        w.set_busy(true);
        w.set_busy_text(tr("Kod qoʻllanmoqda…", "Применяем код…", "Applying the code…"));
        ui.global::<Keyboard>().set_focused(false);
        log::info!("wizard: applying an install code");
        let weak = Rc::downgrade(self);
        let window = self.ui.clone();
        spawn(Lane::EngineLong, move || redeem(&code, window), move |res| {
            let Some(app) = weak.upgrade() else { return };
            let ui = app.ui();
            let w = ui.global::<Wizard>();
            w.set_busy(false);
            match res {
                Ok(done) => {
                    log::info!("wizard: install code applied for {:?} (restart {}, brand {:?})", done.tenant, done.restart, done.brand);
                    engine::forget_presets();
                    let brand = match &done.brand {
                        Ok(true) => {
                            app.wizard.borrow_mut().brand_applied = true;
                            format!(" {}", tr("Restoran koʻrinishi qoʻyildi.", "Оформление ресторана применено.", "The restaurant's look is applied."))
                        }
                        Ok(false) => String::new(),
                        Err(e) => format!(" {} ({e})", tr("Koʻrinishni yuklab boʻlmadi.", "Оформление загрузить не удалось.", "The look could not be downloaded.")),
                    };
                    w.set_done_title(if done.tenant.is_empty() {
                        tr("Kassa tayyor", "Касса готова", "This till is ready")
                    } else {
                        format!("{} · {}", done.tenant, tr("kassa tayyor", "касса готова", "the till is ready")).into()
                    });
                    let what = if done.already {
                        tr(
                            "Kassa serveri avvalroq sozlangan edi: hech narsa oʻzgarmadi, kod ishlatilmadi.",
                            "Сервер кассы уже был настроен: ничего не изменилось, код не потрачен.",
                            "The till server was set up before: nothing changed and the code was not used.",
                        )
                    } else {
                        tr("Bulut sinxronlash va litsenziya sozlandi.", "Облачная синхронизация и лицензия настроены.", "Cloud sync and the licence are set up.")
                    };
                    w.set_done_text(format!("{what}{brand}").into());
                    if done.restart {
                        app.engine_restarting();
                    }
                    app.wizard_step(3);
                }
                Err(e) => {
                    w.set_error(e.into());
                }
            }
        });
    }

    /// By hand: the server keeps its own settings; a licence that is not
    /// active yet is registered here (nobody can sign in without one, so it
    /// cannot wait for Settings).
    fn wizard_by_hand(self: &Rc<Self>) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        log::info!("wizard: main till set up by hand");
        engine::forget_presets();
        w.set_done_title(tr("Kassa tayyor", "Касса готова", "This till is ready"));
        w.set_done_text(tr(
            "Kassa serveri oʻz sozlamalarini saqlaydi. Bulut sinxronlash va litsenziyani keyinroq Sozlamalar → Server boshqaruvi boʻlimida sozlash mumkin.",
            "Сервер кассы хранит свои настройки. Облачную синхронизацию и лицензию можно настроить позже в Настройки → Управление сервером.",
            "The till server keeps its own settings. Cloud sync and the licence can be set up later in Settings → Server control.",
        ));
        if !w.get_engine_installed() {
            self.wizard_step(3);
            return;
        }
        w.set_busy(true);
        w.set_busy_text(tr("Litsenziya tekshirilmoqda…", "Проверяем лицензию…", "Checking the licence…"));
        let weak = Rc::downgrade(self);
        spawn(
            Lane::EngineLong,
            || -> Result<Option<Vec<super::server::Plan>>, String> {
                let control = wait_for_control(Duration::from_secs(60))?;
                let status = control.call("license_status", json!([])).map_err(|e| e.to_string())?;
                if status.pointer("/license/status").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("ACTIVE")) {
                    return Ok(None);
                }
                let plans = control.raw("license_plans", json!([]), Duration::from_secs(60)).ok().map(|a| super::server::parse_plans(a.get("data").unwrap_or(&Value::Null)));
                Ok(Some(plans.filter(|p| !p.is_empty()).unwrap_or_else(super::server::fallback_plans)))
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let w = ui.global::<Wizard>();
                w.set_busy(false);
                match res {
                    Ok(None) => app.wizard_step(3),
                    Ok(Some(plans)) => {
                        log::info!("wizard: the licence is not active yet: registration offered ({} plans)", plans.len());
                        w.set_plans(ModelRc::new(VecModel::from(
                            plans.iter().map(|p| crate::PlanRow { name: p.name.clone().into(), price: p.price.clone().into(), note: p.note.clone().into(), current: false }).collect::<Vec<_>>(),
                        )));
                        w.set_plan(if plans.is_empty() { -1 } else { 0 });
                        app.wizard.borrow_mut().plans = plans.into_iter().map(|p| p.id).collect();
                        app.wizard_step(4);
                    }
                    // The server does not answer: set up later in Settings.
                    Err(e) => {
                        log::warn!("wizard: the licence could not be checked: {e}");
                        app.wizard_step(3);
                    }
                }
            },
        );
    }

    /// The licence step: this till registered with the control center.
    fn wizard_register(self: &Rc<Self>, email: &str) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        let email = email.trim().to_string();
        if !email.contains('@') || email.len() < 5 {
            w.set_error(tr("Egasining emailini yozing", "Укажите email владельца", "Type the owner's email"));
            return;
        }
        let Some(plan) = usize::try_from(w.get_plan()).ok().and_then(|i| self.wizard.borrow().plans.get(i).cloned()) else {
            w.set_error(tr("Tarifni tanlang", "Выберите тариф", "Pick a plan"));
            return;
        };
        w.set_error(SharedString::new());
        w.set_busy(true);
        w.set_busy_text(tr("Roʻyxatdan oʻtkazilmoqda…", "Регистрируем…", "Registering…"));
        ui.global::<Keyboard>().set_focused(false);
        log::info!("wizard: registering this till's licence (plan {plan})");
        let weak = Rc::downgrade(self);
        spawn(
            Lane::EngineLong,
            move || -> Result<(), String> {
                let control = wait_for_control(Duration::from_secs(30))?;
                let answer = control.raw("license_register", json!([email, plan]), Duration::from_secs(60)).map_err(|e| e.to_string())?;
                if answer.get("ok").and_then(Value::as_bool) == Some(false) {
                    return Err(control::error_text(&answer, "license_register"));
                }
                Ok(())
            },
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let w = ui.global::<Wizard>();
                w.set_busy(false);
                match res {
                    Ok(()) => {
                        log::info!("wizard: the licence is registered");
                        w.set_done_text(tr(
                            "Kassa roʻyxatdan oʻtkazildi. Bulut sinxronlashni keyinroq Sozlamalar → Server boshqaruvi boʻlimida sozlash mumkin.",
                            "Касса зарегистрирована. Облачную синхронизацию можно настроить позже в Настройки → Управление сервером.",
                            "The till is registered. Cloud sync can be set up later in Settings → Server control.",
                        ));
                        app.wizard_step(3);
                    }
                    Err(e) => w.set_error(e.into()),
                }
            },
        );
    }

    /// The licence later: the till waits for it (the licence screen says so
    /// and offers this wizard again).
    fn wizard_later(&self) {
        let ui = self.ui();
        let w = ui.global::<Wizard>();
        w.set_done_text(tr(
            "Litsenziya roʻyxatdan oʻtkazilmaguncha kassa buyurtma olmaydi. Litsenziya ekranidagi «Bu kassani sozlang» tugmasi bu yerga qaytaradi.",
            "Пока лицензия не зарегистрирована, касса не принимает заказы. Кнопка «Настройка кассы» на экране лицензии вернёт сюда.",
            "Until its licence is registered the till takes no orders. «Set up this till» on the licence screen brings you back here.",
        ));
        self.wizard_step(3);
    }

    fn wizard_finish(self: &Rc<Self>) {
        let ui = self.ui();
        ui.global::<Wizard>().set_open(false);
        engine::forget_presets();
        log::info!("wizard: done, this PC is a {}", self.settings.borrow().server_role);
        // A new brand pack is read when the till starts.
        if self.wizard.borrow().brand_applied {
            log::info!("starting the till again for the restaurant's brand pack");
            if let Ok(exe) = std::env::current_exe()
                && std::process::Command::new(exe).arg("--relaunch").spawn().is_ok()
            {
                let _ = slint::quit_event_loop();
                return;
            }
        }
        if self.settings.borrow().is_main() {
            self.start_engine_watch();
        }
        self.check_server();
    }
}

/// Redeems the code through the till server (waiting for its control API
/// while it starts, and for its database: a code is redeemed only on a
/// ready server), then fetches the brand pack.
fn redeem(code: &str, window: slint::Weak<AppWindow>) -> Result<Applied, String> {
    let control = wait_for_control(Duration::from_secs(90))?;
    let options = json!({ "till_version": env!("CARGO_PKG_VERSION") });
    let until = Instant::now() + Duration::from_secs(6 * 60);
    let answer = loop {
        let answer = control.raw("setup_from_install_code", json!([code, "main", options]), control::timeout_for("setup_from_install_code")).map_err(|e| say_redeem(&e))?;
        if answer.get("ok").and_then(Value::as_bool) != Some(false) {
            break answer;
        }
        let refusal = answer.get("code").and_then(Value::as_str).unwrap_or("").to_string();
        let tenant = answer.pointer("/tenant/name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        match refusal.as_str() {
            // The server is still starting: the code waits for it.
            "DATABASE_NOT_READY" if Instant::now() < until => {
                let text = tr("Kassa serveri hali maʼlumotlar bazasini ishga tushirmoqda — kod keyin qoʻllanadi…", "Сервер кассы ещё запускает базу данных — код применится после…", "The till server is still starting its database; the code goes in after…");
                let _ = window.upgrade_in_event_loop(move |ui| ui.global::<Wizard>().set_busy_text(text));
                std::thread::sleep(Duration::from_secs(3));
            }
            "ALREADY_REGISTERED" => return Ok(Applied { tenant, restart: false, brand: Ok(false), already: true }),
            _ => return Err(say_refusal(&refusal, &control::error_text(&answer, "setup_from_install_code"))),
        }
    };
    let tenant = answer.pointer("/tenant/name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let restart = answer.get("restart_required").and_then(Value::as_bool).unwrap_or(false);
    let url = answer
        .get("brand_pack_url")
        .and_then(Value::as_str)
        .or_else(|| answer.pointer("/brand_pack/url").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    let sha = answer
        .get("brand_pack_sha256")
        .and_then(Value::as_str)
        .or_else(|| answer.pointer("/brand_pack/sha256").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    let brand = if url.is_empty() { Ok(false) } else { install_brand_pack(&url, &sha).map(|_| true) };
    if restart && let Err(e) = control.call("engine_restart", json!(["install code applied"])) {
        log::warn!("the till server did not restart after the install code: {e}");
    }
    Ok(Applied { tenant, restart, brand, already: false })
}

/// The control API of this PC's server, once it answers.
fn wait_for_control(wait: Duration) -> Result<Control, String> {
    let until = Instant::now() + wait;
    loop {
        if let Some(c) = engine::control()
            && c.healthy()
        {
            return Ok(c);
        }
        if Instant::now() > until {
            return Err(tr(
                "Kassa serveri hali javob bermayapti. Biroz kutib, qayta urinib koʻring.",
                "Сервер кассы ещё не отвечает. Подождите немного и попробуйте снова.",
                "The till server does not answer yet. Wait a moment and try again.",
            )
            .into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// A transport failure of the install code (or a refusal carried in the
/// text, as older answers have it), in the cashier's words.
fn say_redeem(e: &ControlError) -> String {
    let text = e.to_string();
    if let ControlError::Failed(m) = e {
        let code = m.split([':', ' ']).next().unwrap_or("").trim().to_uppercase();
        return say_refusal(&code, m);
    }
    if matches!(e, ControlError::Missing(_)) {
        return tr(
            "Bu kassa serveri versiyasi oʻrnatish kodini bilmaydi: uni yangilang yoki qoʻlda sozlang.",
            "Эта версия сервера кассы не знает кодов установки: обновите её или настройте вручную.",
            "This till server version does not take install codes: update it, or set it up by hand.",
        )
        .into();
    }
    if e.is_down() {
        return tr(
            "Kassa serveri javob bermayapti. Biroz kutib, qayta urinib koʻring.",
            "Сервер кассы не отвечает. Подождите немного и попробуйте снова.",
            "The till server does not answer. Wait a moment and try again.",
        )
        .into();
    }
    format!("{} ({text})", tr("Kodni qoʻllab boʻlmadi", "Не удалось применить код", "The code could not be applied"))
}

/// The till server's refusal codes for an install code (its report), in
/// the cashier's words; anything else keeps the server's English.
fn say_refusal(code: &str, error: &str) -> String {
    let said = match code {
        "INSTALL_CODE_UNKNOWN" | "INSTALL_CODE_INVALID" => {
            tr("Bunday kod yoʻq — uni tekshirib qayta yozing.", "Такого кода нет — проверьте и введите снова.", "There is no such code: check it and type it again.")
        }
        "INSTALL_CODE_USED" => tr(
            "Bu kod allaqachon ishlatilgan. Boshqaruv markazida yangisini oling.",
            "Этот код уже использован. Получите новый в центре управления.",
            "This code was already used. Get a new one in the control center.",
        ),
        "INSTALL_CODE_EXPIRED" => tr(
            "Bu kodning muddati tugagan. Boshqaruv markazida yangisini oling.",
            "Срок действия кода истёк. Получите новый в центре управления.",
            "This code has expired. Get a new one in the control center.",
        ),
        "RATE_LIMITED" => tr("Urinishlar juda koʻp — bir daqiqadan keyin qayta urinib koʻring.", "Слишком много попыток — попробуйте через минуту.", "Too many tries: try again in a minute."),
        "CONTROL_CENTER_UNREACHABLE" => tr(
            "Boshqaruv markaziga ulanib boʻlmadi: internetni tekshirib, qayta urinib koʻring.",
            "Нет связи с центром управления: проверьте интернет и попробуйте снова.",
            "The control center cannot be reached: check the internet and try again.",
        ),
        "CONTROL_CENTER_ERROR" | "CONTROL_CENTER_REDIRECT" => tr(
            "Boshqaruv markazi xato bilan javob berdi — bir necha daqiqadan keyin qayta urinib koʻring.",
            "Центр управления ответил ошибкой — попробуйте через несколько минут.",
            "The control center answered with an error: try again in a few minutes.",
        ),
        "CONTROL_CENTER_NOT_CONFIGURED" | "CONTROL_CENTER_NOT_HTTPS" => tr(
            "Kassa serverida boshqaruv markazi manzili yoʻq yoki https emas (Kengaytirilgan: LICENSE_CONTROL_CENTER_URL). Yoki qoʻlda sozlang.",
            "У сервера кассы нет адреса центра управления или он не https (Дополнительно: LICENSE_CONTROL_CENTER_URL). Или настройте вручную.",
            "The till server has no control center address, or not an https one (Advanced: LICENSE_CONTROL_CENTER_URL). Or set it up by hand.",
        ),
        "DATABASE_NOT_READY" => tr(
            "Kassa serveri hali javob bermayapti. Biroz kutib, qayta urinib koʻring.",
            "Сервер кассы ещё не отвечает. Подождите немного и попробуйте снова.",
            "The till server does not answer yet. Wait a moment and try again.",
        ),
        "APPLY_FAILED" => tr(
            "Kod qabul qilindi, lekin qoʻllanmadi — xuddi shu kod bilan qayta urinib koʻring.",
            "Код принят, но не применился — попробуйте ещё раз с тем же кодом.",
            "The code was accepted but not applied: try again with the same code.",
        ),
        _ => return format!("{} ({})", tr("Kodni qoʻllab boʻlmadi", "Не удалось применить код", "The code could not be applied"), error.trim()),
    };
    said.into()
}

/// Downloads the brand pack (https only, its SHA-256 checked when given),
/// checks it and puts it in the till's brand folder.
fn install_brand_pack(url: &str, sha256: &str) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    if !url.starts_with("https://") {
        return Err(format!("not https: {url}"));
    }
    // A pack is at most 8 MiB of files; its ZIP a little more.
    let bytes = alpha_pos_api::fetch_file(url, Duration::from_secs(90), alpha_pos_pack::brand::MAX_BYTES + 1024 * 1024).map_err(|e| e.to_string())?;
    if !sha256.is_empty() {
        let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if !digest.eq_ignore_ascii_case(sha256) {
            return Err("SHA-256".into());
        }
    }
    let len = bytes.len() as u64;
    let mut zip = alpha_pos_pack::zip::Zip::open(std::io::Cursor::new(bytes), 0, len).map_err(|e| e.to_string())?;
    let pack = alpha_pos_pack::brand::from_zip(&mut zip, "").map_err(|e| e.to_string())?;
    for p in &pack.info.problems {
        log::warn!("brand pack {}: {p}", pack.info.id);
    }
    alpha_pos_pack::brand::install(&pack, &engine::brand_dir()).map_err(|e| e.to_string())?;
    log::info!("brand pack {} v{} installed in {}", pack.info.id, pack.info.version, engine::brand_dir().display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_centers_refusals_have_their_own_words() {
        let used = say_redeem(&ControlError::Failed("INSTALL_CODE_USED: this install code was already used".into()));
        let expired = say_redeem(&ControlError::Failed("INSTALL_CODE_EXPIRED: this install code has expired".into()));
        let unknown = say_redeem(&ControlError::Failed("INSTALL_CODE_UNKNOWN: no such install code".into()));
        let old = say_redeem(&ControlError::Missing("setup_from_install_code".into()));
        let down = say_redeem(&ControlError::Down("connection refused".into()));
        let all = [&used, &expired, &unknown, &old, &down];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b, "each refusal says something of its own");
            }
        }
        // Anything else keeps the server's words, for support.
        assert!(say_redeem(&ControlError::Failed("disk full".into())).contains("disk full"));
    }
}
