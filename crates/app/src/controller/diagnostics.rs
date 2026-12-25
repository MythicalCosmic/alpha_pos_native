//! Settings → Status: everything the till depends on, checked in one go
//! (till server and its answer time, session, live updates, licence,
//! printers, phones, reports, the second screen, this app). Meant to be
//! photographed and sent to support.

use std::rc::Rc;
use std::time::Instant;

use alpha_pos_print::Status;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::App;
use crate::i18n::tr;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Diag, DiagRow, Session};

/// The licence as checked: status, days left, blocked.
type LicenceCheck = Result<(String, Option<i64>, bool), String>;

/// What the last check found (shown together, as answers arrive).
#[derive(Default)]
pub(super) struct DiagState {
    /// The till's answer time (ms), or why it did not answer.
    health: Option<Result<u128, String>>,
    /// Licence: status, days left, blocked.
    licence: Option<LicenceCheck>,
    printers: Vec<(String, Result<Status, String>)>,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let d = ui.global::<Diag>();
    on!(app, d, on_run, |app| app.run_diagnostics());
}

fn row(group: &SharedString, label: SharedString, value: impl Into<SharedString>, state: &str) -> DiagRow {
    DiagRow { group: group.clone(), label, value: value.into(), state: state.into() }
}

impl App {
    fn run_diagnostics(self: &Rc<Self>) {
        let ui = self.ui();
        ui.global::<Diag>().set_busy(true);
        *self.diag.borrow_mut() = DiagState::default();
        self.render_diagnostics();
        let till = self.till();
        let printers: Vec<(String, alpha_pos_print::Printer)> = self.settings.borrow().printers.iter().map(|p| (p.name.clone(), p.printer.clone())).collect();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || {
                let started = Instant::now();
                let health = till.health().map(|_| started.elapsed().as_millis()).map_err(|e| e.to_string());
                let licence = till.licence().map(|l| (l.status, l.days_remaining, l.is_blocked)).map_err(|e| e.to_string());
                (health, licence)
            },
            move |(health, licence)| {
                let Some(app) = weak.upgrade() else { return };
                {
                    let mut d = app.diag.borrow_mut();
                    d.health = Some(health);
                    d.licence = Some(licence);
                }
                app.render_diagnostics();
            },
        );
        // Printers answer slowly (or never): ask them on the print lane.
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Print,
            move || printers.into_iter().map(|(name, p)| (name, p.status().map_err(|e| super::printing::print_problem(&e)))).collect::<Vec<_>>(),
            move |answers| {
                let Some(app) = weak.upgrade() else { return };
                app.diag.borrow_mut().printers = answers;
                app.ui().global::<Diag>().set_busy(false);
                app.render_diagnostics();
            },
        );
    }

    fn render_diagnostics(&self) {
        let ui = self.ui();
        let s = self.settings.borrow();
        let mut rows = Vec::new();

        let g = tr("Kassa serveri", "Сервер кассы", "Till server");
        rows.push(row(&g, tr("Manzil", "Адрес", "Address"), s.server.trim_start_matches("http://"), ""));
        let d = self.diag.borrow();
        match &d.health {
            Some(Ok(ms)) => rows.push(row(&g, tr("Javob vaqti", "Время ответа", "Answer time"), format!("{ms} ms"), if *ms < 300 { "ok" } else { "warn" })),
            Some(Err(e)) => rows.push(row(&g, tr("Javob vaqti", "Время ответа", "Answer time"), e.clone(), "bad")),
            None => {}
        }
        match &d.licence {
            Some(Ok((status, days, blocked))) => {
                let days = days.map(|d| format!(" · {d} {}", tr("kun qoldi", "дн. осталось", "days left"))).unwrap_or_default();
                rows.push(row(&g, tr("Litsenziya", "Лицензия", "Licence"), format!("{status}{days}"), if *blocked { "warn" } else { "ok" }));
            }
            Some(Err(e)) => rows.push(row(&g, tr("Litsenziya", "Лицензия", "Licence"), e.clone(), "bad")),
            None => {}
        }
        let who = super::current_user();
        rows.push(row(
            &g,
            tr("Sessiya", "Сессия", "Session"),
            if who.is_empty() { tr("hech kim kirmagan", "никто не вошёл", "nobody signed in").to_string() } else { who },
            if self.s.borrow().user.is_some() { "ok" } else { "warn" },
        ));
        let online = ui.global::<Session>().get_online();
        rows.push(row(
            &g,
            tr("Jonli yangilanishlar", "Живые обновления", "Live updates"),
            if online { tr("ulangan", "подключены", "connected") } else { tr("uzilgan", "нет связи", "disconnected") },
            if online { "ok" } else { "warn" },
        ));

        let g = tr("Printerlar", "Принтеры", "Printers");
        if s.printers.is_empty() {
            rows.push(row(&g, tr("Printerlar", "Принтеры", "Printers"), tr("sozlanmagan", "не настроены", "none set up"), "warn"));
        }
        for p in &s.printers {
            let answer = d.printers.iter().find(|(name, _)| *name == p.name).map(|(_, r)| r);
            let (value, state) = match answer {
                None => (p.printer.connection.to_string(), ""),
                Some(Ok(Status::Ready)) | Some(Ok(Status::Unknown)) => {
                    (format!("{} · {}", p.printer.connection, tr("javob berdi", "отвечает", "answers")), "ok")
                }
                Some(Ok(Status::PaperLow)) => (tr("qogʻoz kam", "мало бумаги", "paper low").to_string(), "warn"),
                Some(Ok(other)) => (format!("{other:?}"), "bad"),
                Some(Err(e)) => (e.clone(), "bad"),
            };
            rows.push(row(&g, p.name.clone().into(), value, state));
        }

        let g = tr("Ulanishlar", "Подключения", "Links");
        let phones = ui.global::<crate::Calls>();
        rows.push(row(
            &g,
            tr("Operator telefonlari", "Телефоны операторов", "Operator phones"),
            phones.get_status_label(),
            match phones.get_status().as_str() {
                "on" => "ok",
                "problem" => "bad",
                _ => "",
            },
        ));
        let reports = ui.global::<crate::Reports>();
        rows.push(row(
            &g,
            tr("Telegram hisobotlari", "Отчёты в Telegram", "Telegram reports"),
            if reports.get_note().is_empty() { tr("oʻchiq", "выключены", "off") } else { reports.get_note() },
            match reports.get_state().as_str() {
                "running" => "ok",
                "problem" => "bad",
                _ => "",
            },
        ));
        let second = match s.customer_display.as_str() {
            "mirror" => tr("mijoz chekni koʻradi", "клиент видит заказ", "customer sees the ticket"),
            "queue" => tr("buyurtma raqamlari tablosi", "табло номеров заказов", "order numbers board"),
            _ => tr("oʻchiq", "выключен", "off"),
        };
        rows.push(row(&g, tr("Ikkinchi monitor", "Второй монитор", "Second monitor"), second, ""));
        rows.push(row(
            &g,
            tr("Yangilanishlar", "Обновления", "Updates"),
            if s.update_url.is_empty() {
                tr("manzil kiritilmagan", "адрес не указан", "no address set").to_string()
            } else {
                s.update_url.clone()
            },
            "",
        ));

        let g = tr("Dastur", "Программа", "App");
        rows.push(row(&g, tr("Versiya", "Версия", "Version"), format!("Alpha POS {}", env!("CARGO_PKG_VERSION")), ""));
        // Which brand pack dresses this till, and whether it read cleanly.
        if let Some(pack) = crate::brand::pack() {
            let problems = crate::brand::get().problems.len();
            let mut text = format!("{} · {} v{}", crate::brand::name(), pack.id, pack.version);
            if problems > 0 {
                text = format!("{text} · {problems} {}", tr("ta muammo (jurnalda)", "проблем(ы) в журнале", "problem(s) in the log"));
            }
            rows.push(row(&g, tr("Brend paketi", "Пакет бренда", "Brand pack"), text, if problems > 0 { "warn" } else { "ok" }));
        }
        rows.push(row(
            &g,
            tr("Chizish", "Отрисовка", "Drawing"),
            if s.renderer == "software" {
                tr("videokartasiz", "без видеокарты", "software")
            } else {
                tr("videokarta (GPU)", "видеокарта (GPU)", "graphics card (GPU)")
            },
            "",
        ));
        rows.push(row(&g, tr("Kompyuter", "Компьютер", "Computer"), format!("{} · {}", std::env::consts::OS, s.device_id), ""));
        rows.push(row(&g, tr("Sozlamalar fayli", "Файл настроек", "Settings file"), crate::config::path().display().to_string(), ""));
        rows.push(row(&g, tr("Jurnal fayli", "Файл журнала", "Log file"), crate::logfile::path().display().to_string(), ""));

        // What went wrong lately, from the log: for the support photo.
        let problems = crate::logfile::recent_problems(5);
        if !problems.is_empty() {
            let g = tr("Oxirgi muammolar", "Последние проблемы", "Recent problems");
            for line in problems {
                // "2026-11-12 08:01:00 WARN  api: …" → time, then the message.
                let (when, what) = (line.get(11..16).unwrap_or(""), line.get(26..).unwrap_or(&line));
                rows.push(row(&g, when.into(), what.to_string(), if line.get(20..25) == Some("ERROR") { "bad" } else { "warn" }));
            }
        }
        drop(d);
        drop(s);
        ui.global::<Diag>().set_rows(ModelRc::new(VecModel::from(rows)));
    }
}
