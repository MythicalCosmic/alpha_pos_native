//! The till server on a main till. The till starts it headless when it is
//! not running, shows a calm start-up screen with its phase until the POS
//! server answers, then the sign-in; a failed start shows the reason, «Try
//! again» and «Details», never a dead end. Afterwards a quiet watch starts
//! it again if it stopped by itself. Closing the till leaves it running.
//! Also Settings → Till connection: main till or terminal, and finding the
//! main till on the network.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alpha_pos_api::Till;
use alpha_pos_api::control::ControlError;
use alpha_pos_api::discovery::{self, Found};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, TimerMode, VecModel};

use super::App;
use crate::engine::{self, Seen};
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Engine, FoundTill, Login, LogLine, Nav, Screen};

/// The start-up screen looks this often while the server boots.
const FAST: Duration = Duration::from_secs(1);
/// After that, whether the server still runs.
const SLOW: Duration = Duration::from_secs(30);
/// A server stopped this long is started again (an update or a restart
/// brings it back by itself within seconds).
const STOPPED_FOR: Duration = Duration::from_secs(60);
/// A start that writes no state file for this long has failed.
const NO_SIGN: Duration = Duration::from_secs(90);
/// One phase for this long: shown as stuck (the watch goes on). Updating
/// the database on a weak PC may take longer, and is never interrupted.
const STUCK: Duration = Duration::from_secs(5 * 60);
const STUCK_MIGRATING: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(super) struct EngineWatch {
    /// The start-up screen is up since then.
    since: Option<Instant>,
    /// The till started the server then.
    launched: Option<Instant>,
    /// First seen stopped (for STOPPED_FOR).
    stopped_since: Option<Instant>,
    /// A manager stopped it in Settings: no automatic start.
    pub(super) stopped_by_hand: bool,
    /// A probe is out.
    probing: bool,
    /// The last phase seen, for the log.
    phase: String,
    /// The server answered since the till started.
    pub(super) ready_once: bool,
    /// Looks in a row that found the POS server silent (after it was ready).
    silent: u32,
    /// How often the watch looks now.
    every: Option<Duration>,
    /// A restart was asked for then: until the server is seen going down
    /// (or 20 s pass), its old POS server answering does not end the
    /// start-up screen.
    restart_asked: Option<Instant>,
    saw_down: bool,
    /// The phase the start-up screen shows, and since when (a phase that
    /// lasts over five minutes is shown as stuck).
    shown_phase: Option<(String, Instant)>,
    /// The cashier left the start-up screen for «Till address»: the watch
    /// goes on without showing it again (until a retry or a restart).
    dismissed: bool,
    /// The tills found on the network (Settings → Till connection).
    found: Vec<Found>,
}

/// What one look found.
struct Probe {
    seen: Seen,
    healthy: bool,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let e = ui.global::<Engine>();
    on!(app, e, on_retry, |app| app.engine_retry());
    on!(app, e, on_show_details, |app| app.engine_details());
    on!(app, e, on_hide_details, |app| app.ui().global::<Engine>().set_details_open(false));
    on!(app, e, on_other_address, |app| app.open_connect());
    on!(app, e, on_set_role, |app, i| app.set_server_role(if i == 0 { "main" } else { "terminal" }));
    on!(app, e, on_search, |app| app.search_tills());
    on!(app, e, on_use_found, |app, i| {
        let url = app.engine.borrow().found.get(i as usize).map(|f| f.pos_url.clone());
        if let Some(url) = url {
            app.change_server(&url);
        }
    });
    app.render_role();
}

impl App {
    /// The till's address, typed: from the sign-in's address pill or the
    /// start-up screen's «Till address» (which then goes; the watch carries
    /// on quietly). The first-run wizard asks for an address itself.
    pub(super) fn open_connect(&self) {
        let ui = self.ui();
        if ui.global::<crate::Wizard>().get_open() {
            return;
        }
        ui.global::<Engine>().set_startup(false);
        {
            let mut w = self.engine.borrow_mut();
            w.since = None;
            w.dismissed = true;
        }
        ui.global::<Nav>().set_screen(Screen::Connect);
    }

    pub(super) fn render_role(&self) {
        let main = self.settings.borrow().is_main();
        self.ui().global::<Engine>().set_role(i32::from(!main));
    }

    /// At start (and after the wizard): a main till with a till server on
    /// this PC watches it; anything else talks to its address as always.
    pub(super) fn start_engine_watch(self: &Rc<Self>) {
        self.render_role();
        if !self.settings.borrow().is_main() {
            self.engine_tick.stop();
            return;
        }
        if engine::seen() == Seen::Absent {
            log::info!("main till without a till server on this PC ({}): the address is used as it is", engine::exe().display());
            self.engine_tick.stop();
            return;
        }
        self.engine_probe();
    }

    /// A restart was asked for (Settings, an install code, an update): the
    /// start-up screen until the server is back.
    pub(super) fn engine_restarting(self: &Rc<Self>) {
        {
            let mut w = self.engine.borrow_mut();
            w.restart_asked = Some(Instant::now());
            w.saw_down = false;
            w.stopped_by_hand = false;
            w.dismissed = false;
        }
        self.engine_overlay(true);
    }

    /// Shows the start-up screen (if it is not up) and looks every second.
    pub(super) fn engine_overlay(self: &Rc<Self>, restarting: bool) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        if self.engine.borrow().since.is_none() {
            self.engine.borrow_mut().since = Some(Instant::now());
            e.set_failed(false);
            e.set_problem(SharedString::new());
            e.set_details_open(false);
            e.set_step(0);
            e.set_title(tr("Tayyorlanmoqda", "Готовим кассу", "Getting the till ready"));
            e.set_detail(SharedString::new());
        }
        e.set_restarting(restarting);
        e.set_startup(true);
        self.engine_every(FAST);
    }

    fn engine_every(self: &Rc<Self>, every: Duration) {
        if self.engine.borrow().every == Some(every) && self.engine_tick.running() {
            return;
        }
        self.engine.borrow_mut().every = Some(every);
        let weak = Rc::downgrade(self);
        self.engine_tick.start(TimerMode::Repeated, every, move || {
            if let Some(app) = weak.upgrade() {
                app.engine_probe();
            }
        });
    }

    /// One look: the state file, and whether the POS server answers.
    fn engine_probe(self: &Rc<Self>) {
        if self.engine.borrow().probing || !self.settings.borrow().is_main() {
            return;
        }
        self.engine.borrow_mut().probing = true;
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Engine,
            move || {
                let seen = engine::seen();
                let healthy = till.health().is_ok();
                Probe { seen, healthy }
            },
            move |probe| {
                if let Some(app) = weak.upgrade() {
                    app.engine.borrow_mut().probing = false;
                    app.engine_seen(probe);
                }
            },
        );
    }

    fn engine_seen(self: &Rc<Self>, probe: Probe) {
        // The server may have moved its POS port (engine.json says where).
        if let Seen::Running(state) = &probe.seen {
            self.follow_pos_port(state.pos_port());
        }
        // A server that answers while its state file says it is starting or
        // stopping is not ready yet (a restart, an update); a server without
        // a state file (an older one) that answers is.
        let says_ready = match &probe.seen {
            Seen::Running(s) => s.phase == "ready" || s.phase.is_empty(),
            _ => true,
        };
        let probe = Probe { healthy: probe.healthy && says_ready, ..probe };
        let going_down = !probe.healthy || !matches!(&probe.seen, Seen::Running(s) if s.phase == "ready");
        let still_old = {
            let mut w = self.engine.borrow_mut();
            if going_down {
                w.saw_down = true;
            }
            w.restart_asked.is_some_and(|at| !w.saw_down && at.elapsed() < Duration::from_secs(20))
        };
        if probe.healthy && !still_old {
            self.engine_ready();
            return;
        }
        if probe.healthy {
            // The server that was asked to restart still answers: wait.
            return;
        }
        let up = self.engine.borrow().since.is_some();
        let ready_once = self.engine.borrow().ready_once;
        if !up && self.engine.borrow().dismissed {
            // Left for «Till address»: watched quietly.
            return;
        }
        match probe.seen {
            Seen::Running(state) => {
                self.engine.borrow_mut().stopped_since = None;
                if state.phase != self.engine.borrow().phase {
                    log::info!("till server: {} {}", state.phase, state.message);
                    self.engine.borrow_mut().phase = state.phase.clone();
                }
                // While the till works, one slow answer is no reason to cover
                // it: three in a row (about 15 s) are.
                if ready_once && !up {
                    let silent = {
                        let mut w = self.engine.borrow_mut();
                        w.silent += 1;
                        w.silent
                    };
                    if silent < 3 && state.phase == "ready" {
                        self.engine_every(Duration::from_secs(5));
                        return;
                    }
                    log::warn!("the till server stopped answering ({}): showing the start-up screen", state.phase);
                }
                // Up and running, the POS server not yet: the start-up screen.
                if !up {
                    self.engine_overlay(ready_once || state.restarting || state.updating);
                }
                self.render_state(&state);
            }
            Seen::Stopped => {
                let now = Instant::now();
                let (by_hand, launched, stopped_since) = {
                    let w = self.engine.borrow();
                    (w.stopped_by_hand, w.launched, w.stopped_since)
                };
                if by_hand {
                    return;
                }
                // At the till's start: at once; later: only once it stayed down.
                let start_now = if self.engine.borrow().ready_once {
                    let since = stopped_since.unwrap_or(now);
                    self.engine.borrow_mut().stopped_since = Some(since);
                    now.duration_since(since) >= STOPPED_FOR
                } else {
                    true
                };
                match launched {
                    Some(at) if now.duration_since(at) < NO_SIGN => {
                        self.render_phase("launching", "");
                    }
                    Some(_) if !self.ui().global::<Engine>().get_failed() => {
                        log::warn!("the till server did not start within {} s", NO_SIGN.as_secs());
                        let mut text = tr(
                            "Kassa serveri ishga tushmadi. Batafsil maʼlumotni koʻring yoki qayta urinib koʻring.",
                            "Сервер кассы не запустился. Посмотрите подробности или попробуйте ещё раз.",
                            "The till server did not start. See the details, or try again.",
                        )
                        .to_string();
                        if let Some(last) = engine::log_tail(1).pop() {
                            text = format!("{text}\n{last}");
                        }
                        self.engine_failed(&text);
                    }
                    Some(_) => {}
                    None if start_now => self.engine_launch(),
                    None => {}
                }
            }
            Seen::Absent => {
                if up {
                    self.engine_failed(&tr(
                        "Bu kompyuterda kassa serveri oʻrnatilmagan. Asosiy kassa uchun Alpha POS oʻrnatuvchisini ishga tushiring yoki kassa manzilini kiriting.",
                        "На этом компьютере не установлен сервер кассы. Запустите установщик Alpha POS для основной кассы или укажите адрес кассы.",
                        "The till server is not installed on this computer. Run the Alpha POS setup for a main till, or type the till's address.",
                    ));
                }
            }
        }
    }

    fn engine_launch(self: &Rc<Self>) {
        self.engine.borrow_mut().launched = Some(Instant::now());
        let restarting = self.engine.borrow().ready_once;
        match engine::start_headless() {
            Ok(_) => {
                self.engine_overlay(restarting);
                self.render_phase("launching", "");
            }
            Err(e) => {
                log::error!("could not start the till server: {e}");
                self.engine_overlay(false);
                self.engine_failed(&format!("{}\n{e}", tr("Kassa serverini ishga tushirib boʻlmadi.", "Не удалось запустить сервер кассы.", "The till server could not be started.")));
            }
        }
    }

    /// The POS server answers: the start-up screen goes, the sign-in comes.
    fn engine_ready(self: &Rc<Self>) {
        let was_up = {
            let mut w = self.engine.borrow_mut();
            w.ready_once = true;
            w.launched = None;
            w.stopped_since = None;
            w.silent = 0;
            w.restart_asked = None;
            w.saw_down = false;
            w.shown_phase = None;
            w.dismissed = false;
            w.since.take()
        };
        // Ready when the till started: the sign-in loads as always.
        if let Some(since) = was_up {
            log::info!("the till server is ready ({} s)", since.elapsed().as_secs());
            let ui = self.ui();
            let e = ui.global::<Engine>();
            e.set_step(4);
            e.set_startup(false);
            e.set_restarting(false);
            self.check_server();
        }
        self.engine_every(SLOW);
        self.render_engine_summary();
    }

    fn engine_failed(&self, text: &str) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        if !e.get_failed() {
            log::warn!("till server start-up failed: {}", text.replace('\n', " / "));
        }
        e.set_failed(true);
        e.set_title(tr("Kassa serveri ishga tushmadi", "Сервер кассы не запустился", "The till server could not start"));
        e.set_detail(SharedString::new());
        e.set_problem(text.into());
    }

    /// The start-up screen for what engine.json says: a restart or an
    /// update in progress has its own words.
    fn render_state(&self, state: &engine::State) {
        if state.phase == "stopping" && (state.updating || state.restarting) {
            let ui = self.ui();
            let e = ui.global::<Engine>();
            e.set_failed(false);
            e.set_step(0);
            e.set_restarting(true);
            if state.updating {
                e.set_title(tr("Kassa serveri yangilanmoqda…", "Обновляем сервер кассы…", "Updating the till server…"));
                e.set_detail(if state.update_version.is_empty() { SharedString::new() } else { format!("v{}", state.update_version).into() });
            } else {
                e.set_title(tr("Kassa serveri qayta ishga tushmoqda…", "Сервер кассы перезапускается…", "The till server is restarting…"));
                e.set_detail(SharedString::new());
            }
            if let Some(since) = self.engine.borrow().since {
                let s = since.elapsed().as_secs();
                e.set_elapsed(format!("{}:{:02}", s / 60, s % 60).into());
            }
            return;
        }
        self.render_phase(&state.phase, &state.message);
    }

    /// The start-up screen's words for a phase.
    fn render_phase(&self, phase: &str, message: &str) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        if phase == "failed" {
            let text = if message.trim().is_empty() {
                tr("Kassa serveri xato bilan toʻxtadi.", "Сервер кассы остановился с ошибкой.", "The till server stopped with an error.").to_string()
            } else {
                message.trim().to_string()
            };
            self.engine_failed(&text);
            return;
        }
        let (step, title) = match phase {
            "starting_database" => (1, tr("Maʼlumotlar bazasi ishga tushirilmoqda…", "Запускаем базу данных…", "Starting the database…")),
            "migrating" => (2, tr("Maʼlumotlar bazasi yangilanmoqda…", "Обновляем базу данных…", "Updating the database…")),
            "starting_server" | "ready" => (3, tr("Server ishga tushirilmoqda…", "Запускаем сервер…", "Starting the server…")),
            "stopping" => (0, tr("Kassa serveri toʻxtamoqda…", "Сервер кассы останавливается…", "The till server is stopping…")),
            _ => (0, tr("Kassa serveri ishga tushirilmoqda…", "Запускаем сервер кассы…", "Starting the till server…")),
        };
        let since = self.engine.borrow().since;
        // How long the start-up screen has shown this phase.
        let in_phase = {
            let mut w = self.engine.borrow_mut();
            match &w.shown_phase {
                Some((p, at)) if p == phase => at.elapsed(),
                _ => {
                    w.shown_phase = Some((phase.to_string(), Instant::now()));
                    Duration::ZERO
                }
            }
        };
        let slow = in_phase > if phase == "migrating" { STUCK_MIGRATING } else { STUCK } && phase != "launching";
        // A database update is never cut short: only said to take long.
        let stuck = slow && phase != "migrating";
        if e.get_failed() && !stuck {
            // It moved on after a failure (someone retried elsewhere).
            e.set_failed(false);
        }
        e.set_step(step);
        e.set_title(title);
        e.set_detail(if slow && phase == "migrating" {
            tr(
                "Katta maʼlumotlar bazasini yangilash uzoq davom etadi. Kompyuterni oʻchirmang: kassa oʻzi ochiladi.",
                "Обновление большой базы данных идёт долго. Не выключайте компьютер: касса откроется сама.",
                "Updating a big database takes long. Leave the computer on: the till opens by itself.",
            )
        } else if slow {
            tr(
                "Bu bosqich odatdagidan uzoq davom etmoqda. Kuting yoki «Qayta urinish»ni bosing.",
                "Этот шаг идёт дольше обычного. Подождите или нажмите «Повторить».",
                "This step is taking longer than usual. Wait, or tap Try again.",
            )
        } else {
            message.trim().into()
        });
        if stuck && !e.get_failed() {
            e.set_failed(true);
            e.set_problem(tr(
                "Kassa serveri bir bosqichda 5 daqiqadan ortiq turibdi.",
                "Сервер кассы больше 5 минут стоит на одном шаге.",
                "The till server has been on one step for more than 5 minutes.",
            ));
        }
        if let Some(since) = since {
            let s = since.elapsed().as_secs();
            e.set_elapsed(format!("{}:{:02}", s / 60, s % 60).into());
        }
    }

    /// «Try again»: a server that runs is restarted, a stopped one started.
    fn engine_retry(self: &Rc<Self>) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        e.set_failed(false);
        e.set_problem(SharedString::new());
        e.set_details_open(false);
        e.set_title(tr("Kassa serveri ishga tushirilmoqda…", "Запускаем сервер кассы…", "Starting the till server…"));
        {
            let mut w = self.engine.borrow_mut();
            w.since = Some(Instant::now());
            w.stopped_by_hand = false;
            w.stopped_since = None;
            w.dismissed = false;
        }
        log::info!("till server start-up: tried again by the cashier");
        match engine::seen() {
            Seen::Running(_) => {
                let weak = Rc::downgrade(self);
                spawn(
                    Lane::Engine,
                    || engine::control().ok_or(ControlError::Down("no control token".into())).and_then(|c| c.call("engine_restart", json!(["start-up retry from the till"]))),
                    move |res| {
                        let Some(app) = weak.upgrade() else { return };
                        if let Err(e) = res {
                            app.engine_failed(&format!("{}\n{e}", tr("Kassa serverini qayta ishga tushirib boʻlmadi.", "Не удалось перезапустить сервер кассы.", "The till server could not be restarted.")));
                        }
                    },
                );
            }
            _ => {
                self.engine.borrow_mut().launched = None;
                self.engine_launch();
            }
        }
        self.engine_every(FAST);
    }

    /// «Details»: the server's last log lines, from its control API or,
    /// when it does not answer, from its log files.
    fn engine_details(self: &Rc<Self>) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        e.set_details_open(true);
        e.set_details_note(tr("Yuklanmoqda…", "Загружаем…", "Loading…"));
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Engine,
            || {
                let asked = engine::control().and_then(|c| c.call("app_logs", json!(["app", 60])).ok());
                match asked {
                    Some(answer) => (log_lines(&answer, 60), true),
                    None => (engine::log_tail(60).into_iter().map(|l| plain_line(&l)).collect(), false),
                }
            },
            move |(lines, from_server)| {
                let Some(app) = weak.upgrade() else { return };
                let ui = app.ui();
                let e = ui.global::<Engine>();
                let note = match (lines.is_empty(), from_server) {
                    (true, _) => tr("Kassa serveri hali hech narsa yozmagan.", "Сервер кассы ещё ничего не записал.", "The till server has not written anything yet."),
                    (false, true) => SharedString::new(),
                    (false, false) => format!("{}: {}", tr("Fayldan", "Из файла", "From the file"), engine::logs_dir().display()).into(),
                };
                e.set_details_note(note);
                e.set_details(ModelRc::new(VecModel::from(lines)));
            },
        );
    }

    /// The POS port of this PC's own server: engine.json's, else the port of
    /// an address on this PC the till already has, else the usual 8000.
    pub(super) fn own_port(&self) -> u16 {
        if let Some(s) = engine::read_state() {
            return s.pos_port();
        }
        let server = self.settings.borrow().server.clone();
        if crate::config::role_of(&server) == "main"
            && let Some(port) = server.trim_end_matches('/').rsplit(':').next().and_then(|p| p.parse::<u16>().ok())
        {
            return port;
        }
        engine::POS_PORT
    }

    /// A main till talks to its own server, even while it still boots (no
    /// answer is waited for: the start-up screen covers that).
    pub(super) fn use_own_server(self: &Rc<Self>, port: u16) {
        let url = format!("http://127.0.0.1:{port}");
        let moved = self.settings.borrow().server != url;
        {
            let mut s = self.settings.borrow_mut();
            s.server = url.clone();
            s.save();
        }
        if moved {
            log::info!("till address set to {url} (this PC's own till server)");
            let till = Arc::new(Till::new(&url, &self.settings.borrow().device_id));
            self.set_till(till);
            self.ui().global::<Login>().set_server(url.trim_start_matches("http://").into());
            if self.s.borrow().user.is_some() {
                self.signed_out();
            }
        }
        self.render_prefs();
    }

    /// A main till talks to its own server on the port engine.json names.
    fn follow_pos_port(&self, port: u16) {
        let url = format!("http://127.0.0.1:{port}");
        if !self.settings.borrow().is_main() || self.settings.borrow().server == url {
            return;
        }
        // Only an address on this PC is the server's own.
        if crate::config::role_of(&self.settings.borrow().server) != "main" {
            return;
        }
        log::info!("the till server listens on {url}: the till follows");
        {
            let mut s = self.settings.borrow_mut();
            s.server = url.clone();
            s.save();
        }
        let till = Arc::new(Till::new(&url, &self.settings.borrow().device_id));
        self.set_till(till);
        self.ui().global::<Login>().set_server(url.trim_start_matches("http://").into());
    }

    /// Settings → Till connection: this PC becomes a main till or a terminal.
    fn set_server_role(self: &Rc<Self>, role: &str) {
        if !self.can_manage() {
            self.toast(&tr("Buni faqat menejer oʻzgartira oladi", "Это может изменить только менеджер", "Only a manager can change this"), "bad");
            self.render_role();
            return;
        }
        if self.settings.borrow().server_role == role {
            return;
        }
        log::info!("this PC is now a {role}");
        {
            let mut s = self.settings.borrow_mut();
            s.server_role = role.to_string();
            s.save();
        }
        self.render_role();
        if role == "main" {
            let port = self.own_port();
            self.engine.borrow_mut().dismissed = false;
            self.use_own_server(port);
            self.start_engine_watch();
        } else {
            self.engine_tick.stop();
            self.engine.borrow_mut().since = None;
            self.ui().global::<Engine>().set_startup(false);
            self.search_tills();
        }
        self.render_engine_summary();
    }

    /// Asks the network for tills (Settings → Till connection).
    fn search_tills(self: &Rc<Self>) {
        let ui = self.ui();
        let e = ui.global::<Engine>();
        if e.get_searching() {
            return;
        }
        e.set_searching(true);
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Engine,
            || discovery::discover(Duration::from_millis(1500)),
            move |found| {
                let Some(app) = weak.upgrade() else { return };
                log::info!("tills found on the network: {}", found.iter().map(|f| f.pos_url.as_str()).collect::<Vec<_>>().join(", "));
                let ui = app.ui();
                let e = ui.global::<Engine>();
                e.set_searching(false);
                e.set_searched(true);
                e.set_found(ModelRc::new(VecModel::from(found.iter().map(found_row).collect::<Vec<_>>())));
                app.engine.borrow_mut().found = found;
            },
        );
    }

    /// The line under the main till switch: how this PC's server stands.
    pub(super) fn render_engine_summary(&self) {
        let ui = self.ui();
        let text = match engine::seen() {
            Seen::Absent => tr("Bu kompyuterda kassa serveri oʻrnatilmagan", "Сервер кассы на этом компьютере не установлен", "No till server is installed on this computer").to_string(),
            Seen::Stopped => tr("Kassa serveri ishlamayapti", "Сервер кассы не запущен", "The till server is not running").to_string(),
            Seen::Running(s) => {
                let ready = s.phase == "ready";
                format!(
                    "{} {} · {}",
                    tr("Kassa serveri", "Сервер кассы", "Till server"),
                    if s.version.is_empty() { String::new() } else { format!("v{}", s.version) },
                    if ready { tr("ishlayapti", "работает", "running") } else { tr("ishga tushmoqda", "запускается", "starting") }
                )
            }
        };
        ui.global::<Engine>().set_summary(text.into());
    }
}

pub(super) fn found_row(f: &Found) -> FoundTill {
    FoundTill { name: f.name.clone().into(), address: f.pos_url.trim_start_matches("http://").into(), version: f.version.clone().into() }
}

/// The entries of an `app_logs` answer, newest last, at most `limit`.
pub(super) fn log_lines(answer: &Value, limit: usize) -> Vec<LogLine> {
    let entries = answer.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let skip = entries.len().saturating_sub(limit);
    entries.iter().skip(skip).map(entry_line).collect()
}

pub(super) fn entry_line(e: &Value) -> LogLine {
    let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let level = text("level");
    let message = text("message");
    let ts = text("ts");
    // "2026-12-25 09:00:01,123" -> "09:00:01"
    let time = ts.split([' ', 'T']).nth(1).map(|t| t.chars().take(8).collect::<String>()).unwrap_or_default();
    LogLine {
        time: time.into(),
        kind: level_kind(&level).into(),
        level: level.into(),
        source: text("logger").into(),
        text: message.lines().next().unwrap_or("").chars().take(200).collect::<String>().into(),
        full: message.chars().take(4000).collect::<String>().into(),
    }
}

/// A raw line of a log file, read without the server.
pub(super) fn plain_line(line: &str) -> LogLine {
    let upper = line.to_uppercase();
    let level = ["CRITICAL", "ERROR", "WARNING", "INFO", "DEBUG"].into_iter().find(|l| upper.contains(l)).unwrap_or("");
    LogLine {
        time: SharedString::new(),
        kind: level_kind(level).into(),
        level: level.into(),
        source: SharedString::new(),
        text: line.chars().take(200).collect::<String>().into(),
        full: line.into(),
    }
}

fn level_kind(level: &str) -> &'static str {
    match level {
        "ERROR" | "CRITICAL" => "error",
        "WARNING" => "warning",
        _ => "info",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_entries_become_lines() {
        let answer = json!({"ok": true, "entries": [
            {"ts": "2026-12-25 09:00:01,123", "level": "INFO", "logger": "desktop.app", "message": "boot"},
            {"ts": "2026-12-25 09:00:02,456", "level": "ERROR", "logger": "desktop.pg", "message": "could not start\nTraceback ..."},
        ]});
        let lines = log_lines(&answer, 1);
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].time.as_str(), lines[0].kind.as_str(), lines[0].text.as_str()), ("09:00:02", "error", "could not start"));
        assert!(lines[0].full.contains("Traceback"));
        assert_eq!(plain_line("2026-12-25 09:00 WARNING desktop disk almost full").kind, "warning");
    }
}
