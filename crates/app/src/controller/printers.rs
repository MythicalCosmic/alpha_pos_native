//! Settings → Printers and Receipt: finding printers, picking the model,
//! what each printer is for, the print rules, and the receipt designer with
//! a live preview drawn by the print engine itself (what you see is exactly
//! what the paper gets).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_core::model::OrderType;
use alpha_pos_print::{Connection, DiscoverOptions, Found, Job, Preset, Printer, Profile, Status, discover, preset, presets};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, TimerMode, VecModel};

use super::App;
use super::printing::print_problem;
use crate::config::{self, PrinterSetup, ReceiptWhen};
use crate::i18n::tr;
use crate::receipts;
use crate::worker::{Lane, spawn};
use crate::{AppWindow, CategoryChip, FoundRow, PresetRow, PrinterRow, Printers, ReceiptEditor};

const SIZES: [f32; 3] = [0.9, 1.0, 1.15];

/// The printer being added or changed.
struct Draft {
    setup: PrinterSetup,
    found: Vec<Found>,
    presets: Vec<Preset>,
    /// The two ways to reach a Windows queue: RAW bytes or its driver.
    raw: Option<Connection>,
    driver: Option<Connection>,
    is_new: bool,
}

#[derive(Default)]
pub(super) struct PrinterUi {
    draft: Option<Draft>,
    /// The last answer of each printer (by id): its status or a problem.
    statuses: HashMap<String, Result<Status, String>>,
}

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let p = ui.global::<Printers>();
    on!(app, p, on_add, |app| app.printer_add());
    on!(app, p, on_edit, |app, id| app.printer_edit(&id));
    on!(app, p, on_remove, |app, id| app.printer_remove(&id));
    on!(app, p, on_test, |app, id| app.printer_test(&id));
    on!(app, p, on_search, |app, network| app.printer_search(network));
    on!(app, p, on_pick_found, |app, i| app.printer_pick_found(i as usize));
    on!(app, p, on_use_manual, |app| app.printer_use_manual());
    on!(app, p, on_use_virtual, |app| app.printer_use_virtual());
    on!(app, p, on_set_step, |app, i| app.ui().global::<Printers>().set_step(i.clamp(0, 2)));
    on!(app, p, on_pick_preset, |app, i| app.printer_pick_preset(i as usize));
    on!(app, p, on_set_use_driver, |app, on| app.printer_use_driver(on));
    on!(app, p, on_toggle_category, |app, id| app.printer_toggle_category(id as i64));
    on!(app, p, on_set_copies, |app, i| app.ui().global::<Printers>().set_copies(i.clamp(0, 2)));
    on!(app, p, on_test_draft, |app| app.printer_test_draft());
    on!(app, p, on_save, |app| app.printer_save());
    on!(app, p, on_close, |app| {
        app.printer_ui.borrow_mut().draft = None;
        app.ui().global::<Printers>().set_editing(false);
    });
    on!(app, p, on_set_receipt_rule, |app, kind, i| app.change_rules(|r| {
        let kind = [OrderType::Hall, OrderType::Pickup, OrderType::Delivery][(kind as usize).min(2)];
        r.receipt.set(kind, ReceiptWhen::ALL[(i as usize).min(2)]);
    }));
    on!(app, p, on_set_kitchen_on_send, |app, on| app.change_rules(|r| r.kitchen_on_send = on));
    on!(app, p, on_set_online_orders, |app, on| app.change_rules(|r| r.online_orders = on));
    on!(app, p, on_set_drawer_on_cash, |app, on| app.change_rules(|r| r.drawer_on_cash = on));
    on!(app, p, on_set_shift_report_on_close, |app, on| app.change_rules(|r| r.shift_report_on_close = on));
    on!(app, p, on_open_drawer, |app| app.open_drawer(false));
    on!(app, p, on_refresh_status, |app| app.refresh_printer_status());

    let r = ui.global::<ReceiptEditor>();
    on!(app, r, on_changed, |app| app.receipt_changed());
    on!(app, r, on_print_sample, |app| app.print_receipt(&receipts::sample_order(), true));
}

impl App {
    // --- the list -------------------------------------------------------------

    pub(super) fn render_printers(&self) {
        let ui = self.ui();
        let p = ui.global::<Printers>();
        let s = self.settings.borrow();
        let st = self.printer_ui.borrow();
        let rows: Vec<PrinterRow> = s
            .printers
            .iter()
            .map(|setup| {
                let (status, label) = match st.statuses.get(&setup.id) {
                    None => ("unknown", tr("Sozlangan", "Настроен", "Set up")),
                    Some(Ok(s)) => status_words(*s),
                    Some(Err(problem)) => ("problem", SharedString::from(problem.as_str())),
                };
                PrinterRow {
                    id: setup.id.clone().into(),
                    name: setup.name.clone().into(),
                    summary: summary(&setup.printer).into(),
                    kind: kind(&setup.printer.connection).into(),
                    roles: roles(setup).into(),
                    status: status.into(),
                    status_label: label,
                }
            })
            .collect();
        p.set_list(ModelRc::new(VecModel::from(rows)));
        let r = &s.print_rules;
        let rules: Vec<i32> = [OrderType::Hall, OrderType::Pickup, OrderType::Delivery]
            .iter()
            .map(|k| ReceiptWhen::ALL.iter().position(|w| *w == r.receipt.get(*k)).unwrap_or(1) as i32)
            .collect();
        p.set_receipt_rules(ModelRc::new(VecModel::from(rules)));
        let labels: Vec<SharedString> = [OrderType::Hall, OrderType::Pickup, OrderType::Delivery].iter().map(|k| crate::i18n::order_type_label(*k)).collect();
        p.set_type_labels(ModelRc::new(VecModel::from(labels)));
        p.set_kitchen_on_send(r.kitchen_on_send);
        p.set_online_orders(r.online_orders);
        p.set_drawer_on_cash(r.drawer_on_cash);
        p.set_shift_report_on_close(r.shift_report_on_close);
    }

    /// Asks every printer that can answer how it is.
    fn refresh_printer_status(self: &Rc<Self>) {
        for setup in self.settings.borrow().printers.clone() {
            let weak = Rc::downgrade(self);
            let id = setup.id.clone();
            spawn(
                Lane::Print,
                move || setup.printer.status(),
                move |res| {
                    let Some(app) = weak.upgrade() else { return };
                    app.printer_ui.borrow_mut().statuses.insert(id, res.map_err(|e| print_problem(&e)));
                    app.render_printers();
                },
            );
        }
    }

    fn change_rules(&self, edit: impl FnOnce(&mut config::PrintRules)) {
        {
            let mut s = self.settings.borrow_mut();
            edit(&mut s.print_rules);
            s.save();
        }
        self.render_printers();
    }

    fn printer_remove(&self, id: &str) {
        {
            let mut s = self.settings.borrow_mut();
            s.printers.retain(|p| p.id != id);
            s.save();
        }
        self.toast(&tr("Printer oʻchirildi", "Принтер удалён", "Printer removed"), "");
        self.render_printers();
    }

    fn printer_test(self: &Rc<Self>, id: &str) {
        let Some(setup) = self.settings.borrow().printers.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.print_test_page(setup);
    }

    fn print_test_page(self: &Rc<Self>, setup: PrinterSetup) {
        let doc = alpha_pos_print::test_page(&setup.printer.profile, &setup.name, &setup.printer.connection.to_string());
        let ui = self.ui();
        ui.global::<Printers>().set_busy(true);
        let id = setup.id.clone();
        self.print_on(setup, doc, Job::default(), false, move |app, ok| {
            app.ui().global::<Printers>().set_busy(false);
            if ok {
                app.toast(&tr("Sinov sahifasi yuborildi", "Тестовая страница отправлена", "Test page sent"), "good");
                app.printer_ui.borrow_mut().statuses.insert(id, Ok(Status::Ready));
                app.render_printers();
            }
        });
    }

    // --- the editor -----------------------------------------------------------

    fn printer_add(self: &Rc<Self>) {
        let first = self.settings.borrow().printers.is_empty();
        // The first printer is usually the till's: it gets the name and the drawer.
        let mut setup = PrinterSetup {
            name: if first { tr("Kassa printeri", "Принтер кассы", "Till printer").to_string() } else { String::new() },
            drawer: first,
            ..PrinterSetup::default()
        };
        if let Some(p) = preset("generic-80") {
            setup.printer.profile = p.profile;
        }
        self.open_editor(Draft { setup, found: Vec::new(), presets: presets(), raw: None, driver: None, is_new: true }, 0);
        self.printer_search(false);
    }

    fn printer_edit(self: &Rc<Self>, id: &str) {
        let Some(setup) = self.settings.borrow().printers.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let (raw, driver) = match &setup.printer.connection {
            Connection::WindowsRaw { printer } | Connection::WindowsDriver { printer } => {
                (Some(Connection::WindowsRaw { printer: printer.clone() }), Some(Connection::WindowsDriver { printer: printer.clone() }))
            }
            _ => (None, None),
        };
        self.open_editor(Draft { setup, found: Vec::new(), presets: presets(), raw, driver, is_new: false }, 2);
    }

    fn open_editor(&self, draft: Draft, step: i32) {
        self.printer_ui.borrow_mut().draft = Some(draft);
        let ui = self.ui();
        let p = ui.global::<Printers>();
        p.set_step(step);
        p.set_found_pick(-1);
        p.set_error("".into());
        p.set_busy(false);
        p.set_host("".into());
        p.set_port("9100".into());
        self.render_draft();
        p.set_editing(true);
    }

    /// The editor's fields from the draft.
    fn render_draft(&self) {
        let ui = self.ui();
        let p = ui.global::<Printers>();
        let st = self.printer_ui.borrow();
        let Some(d) = st.draft.as_ref() else { return };
        p.set_is_new(d.is_new);
        p.set_found(ModelRc::new(VecModel::from(
            d.found
                .iter()
                .map(|f| FoundRow {
                    label: f.label.clone().into(),
                    detail: f.detail.clone().into(),
                    kind: kind(&f.connection).into(),
                    star: f.preset.is_some() || f.is_default,
                })
                .collect::<Vec<_>>(),
        )));
        p.set_presets(ModelRc::new(VecModel::from(
            d.presets.iter().map(|pr| PresetRow { name: pr.name.into(), family: pr.family.into(), paper: paper(&pr.profile).into() }).collect::<Vec<_>>(),
        )));
        let current = d.presets.iter().position(|pr| pr.profile == d.setup.printer.profile).map_or(-1, |i| i as i32);
        p.set_preset(current);
        p.set_connection_label(if connection_ready(&d.setup.printer.connection) { d.setup.printer.connection.to_string() } else { Default::default() }.into());
        p.set_driver_available(d.driver.is_some());
        p.set_use_driver(matches!(d.setup.printer.connection, Connection::WindowsDriver { .. }));
        p.set_name(d.setup.name.clone().into());
        p.set_receipts(d.setup.receipts);
        p.set_kitchen(d.setup.kitchen);
        p.set_copies((d.setup.copies.clamp(1, 3) - 1) as i32);
        p.set_drawer(d.setup.drawer);
        let s = self.s.borrow();
        let chips: Vec<CategoryChip> = s
            .menu
            .as_ref()
            .map(|m| {
                m.categories.iter().map(|c| CategoryChip { id: c.id as i32, name: c.name.clone().into(), on: d.setup.categories.contains(&c.id) }).collect()
            })
            .unwrap_or_default();
        p.set_categories(ModelRc::new(VecModel::from(chips)));
    }

    /// The editor's fields back into the draft (they are edited in place).
    fn read_draft(&self) {
        let ui = self.ui();
        let p = ui.global::<Printers>();
        let mut st = self.printer_ui.borrow_mut();
        let Some(d) = st.draft.as_mut() else { return };
        d.setup.name = p.get_name().trim().to_string();
        d.setup.receipts = p.get_receipts();
        d.setup.kitchen = p.get_kitchen();
        d.setup.copies = p.get_copies().clamp(0, 2) as u8 + 1;
        d.setup.drawer = p.get_drawer();
    }

    fn printer_search(self: &Rc<Self>, network: bool) {
        let ui = self.ui();
        ui.global::<Printers>().set_searching(true);
        let weak = Rc::downgrade(self);
        let opts = DiscoverOptions { network, ..DiscoverOptions::default() };
        spawn(
            Lane::Side,
            move || discover(&opts),
            move |found| {
                let Some(app) = weak.upgrade() else { return };
                app.ui().global::<Printers>().set_searching(false);
                {
                    let mut st = app.printer_ui.borrow_mut();
                    let Some(d) = st.draft.as_mut() else { return };
                    for f in found {
                        if !d.found.iter().any(|x| x.connection == f.connection) {
                            d.found.push(f);
                        }
                    }
                }
                app.read_draft();
                app.render_draft();
            },
        );
    }

    fn printer_pick_found(&self, i: usize) {
        self.read_draft();
        {
            let mut st = self.printer_ui.borrow_mut();
            let Some(d) = st.draft.as_mut() else { return };
            let Some(f) = d.found.get(i).cloned() else {
                return;
            };
            d.setup.printer.connection = f.connection.clone();
            d.raw = f.driver.as_ref().map(|_| f.connection.clone());
            d.driver = f.driver.clone();
            if let Some(p) = f.preset.and_then(preset) {
                d.setup.printer.profile = p.profile;
            }
            if d.is_new && d.setup.name.is_empty() {
                d.setup.name = f.label.clone();
            }
        }
        let ui = self.ui();
        ui.global::<Printers>().set_found_pick(i as i32);
        self.render_draft();
        ui.global::<Printers>().set_step(1);
    }

    fn printer_use_manual(&self) {
        let ui = self.ui();
        let p = ui.global::<Printers>();
        let host = p.get_host().trim().to_string();
        let Ok(port) = p.get_port().trim().parse::<u16>() else {
            p.set_error(tr("Port raqami notoʻgʻri", "Неверный порт", "That port is not valid"));
            return;
        };
        if host.is_empty() || host.contains(' ') {
            p.set_error(tr("Manzil notoʻgʻri", "Неверный адрес", "That address is not valid"));
            return;
        }
        self.set_draft_connection(Connection::Network { host, port }, tr("Tarmoq printeri", "Сетевой принтер", "Network printer").to_string());
    }

    fn printer_use_virtual(&self) {
        let path = config::dir().join("virtual-printer").display().to_string();
        self.set_draft_connection(Connection::Folder { path }, tr("Virtual printer", "Виртуальный принтер", "Virtual printer").to_string());
    }

    fn set_draft_connection(&self, connection: Connection, name: String) {
        self.read_draft();
        {
            let mut st = self.printer_ui.borrow_mut();
            let Some(d) = st.draft.as_mut() else { return };
            d.setup.printer.connection = connection;
            d.raw = None;
            d.driver = None;
            if d.is_new && d.setup.name.is_empty() {
                d.setup.name = name;
            }
        }
        let ui = self.ui();
        ui.global::<Printers>().set_error("".into());
        self.render_draft();
        ui.global::<Printers>().set_step(1);
    }

    fn printer_pick_preset(&self, i: usize) {
        self.read_draft();
        {
            let mut st = self.printer_ui.borrow_mut();
            let Some(d) = st.draft.as_mut() else { return };
            let Some(p) = d.presets.get(i) else { return };
            d.setup.printer.profile = p.profile.clone();
        }
        self.render_draft();
    }

    fn printer_use_driver(&self, on: bool) {
        self.read_draft();
        {
            let mut st = self.printer_ui.borrow_mut();
            let Some(d) = st.draft.as_mut() else { return };
            let next = if on { d.driver.clone() } else { d.raw.clone() };
            if let Some(c) = next {
                d.setup.printer.connection = c;
            }
        }
        self.render_draft();
    }

    fn printer_toggle_category(&self, id: i64) {
        self.read_draft();
        {
            let mut st = self.printer_ui.borrow_mut();
            let Some(d) = st.draft.as_mut() else { return };
            if let Some(pos) = d.setup.categories.iter().position(|c| *c == id) {
                d.setup.categories.remove(pos);
            } else {
                d.setup.categories.push(id);
            }
        }
        self.render_draft();
    }

    fn printer_test_draft(self: &Rc<Self>) {
        self.read_draft();
        let Some(setup) = self.printer_ui.borrow().draft.as_ref().map(|d| d.setup.clone()) else {
            return;
        };
        if !connection_ready(&setup.printer.connection) {
            self.ui().global::<Printers>().set_error(tr(
                "Avval printer qayerdaligini tanlang",
                "Сначала выберите, где принтер",
                "First choose where the printer is",
            ));
            self.ui().global::<Printers>().set_step(0);
            return;
        }
        self.print_test_page(setup);
    }

    fn printer_save(&self) {
        self.read_draft();
        let ui = self.ui();
        let p = ui.global::<Printers>();
        let Some(draft) = self.printer_ui.borrow_mut().draft.take() else {
            return;
        };
        let mut setup = draft.setup;
        if !connection_ready(&setup.printer.connection) {
            p.set_error(tr("Avval printer qayerdaligini tanlang", "Сначала выберите, где принтер", "First choose where the printer is"));
            p.set_step(0);
            self.printer_ui.borrow_mut().draft =
                Some(Draft { setup, found: draft.found, presets: draft.presets, raw: draft.raw, driver: draft.driver, is_new: draft.is_new });
            return;
        }
        if setup.name.is_empty() {
            setup.name = tr("Printer", "Принтер", "Printer").to_string();
        }
        let saved = {
            let mut s = self.settings.borrow_mut();
            // One drawer, one printer.
            if setup.drawer {
                for other in s.printers.iter_mut() {
                    other.drawer = false;
                }
            }
            match s.printers.iter_mut().find(|x| x.id == setup.id) {
                Some(slot) => *slot = setup,
                None => s.printers.push(setup),
            }
            s.save()
        };
        p.set_editing(false);
        if saved {
            self.toast(&tr("Printer saqlandi", "Принтер сохранён", "Printer saved"), "good");
        } else {
            self.settings_not_saved();
        }
        self.render_printers();
        self.render_receipt_editor();
    }

    // --- the receipt designer -------------------------------------------------

    pub(super) fn render_receipt_editor(&self) {
        let ui = self.ui();
        let r = ui.global::<ReceiptEditor>();
        {
            let s = self.settings.borrow();
            let d = &s.receipt;
            r.set_title(d.title.clone().into());
            r.set_lines(d.lines.clone().into());
            r.set_logo(d.logo);
            r.set_thanks(d.thanks.clone().into());
            r.set_footer(d.footer.clone().into());
            r.set_qr(d.qr);
            r.set_qr_data(d.qr_data.clone().into());
            r.set_qr_caption(d.qr_caption.clone().into());
            r.set_coin_line(d.coin_line);
            r.set_big_number(d.big_number);
            r.set_size(SIZES.iter().enumerate().min_by(|a, b| (a.1 - d.scale).abs().total_cmp(&(b.1 - d.scale).abs())).map_or(1, |(i, _)| i as i32));
        }
        let has_logo = self.has_logo();
        r.set_has_logo(has_logo);
        r.set_logo_hint(if self.own_logo() {
            tr("logo.png topildi", "Найден logo.png", "logo.png found")
        } else if has_logo {
            let owner = crate::brand::receipt_logo_owner();
            // The cafe's name is in it: Turkish has no table line for it.
            let note = if crate::i18n::language() == "tr" {
                format!("{owner} logosu. Kendi logonuzu kullanmak için logo.png dosyasını şu klasöre koyun:")
            } else {
                tr(
                    &format!("{owner} logosi. Oʻzingiznikini qoʻyish uchun logo.png ni shu papkaga joylang:"),
                    &format!("Логотип {owner}. Чтобы поставить свой, положите logo.png в папку:"),
                    &format!("The {owner} logo. To use your own, put logo.png in:"),
                )
                .to_string()
            };
            format!("{note} {}", config::dir().display()).into()
        } else {
            format!(
                "{} {}",
                tr("Oq-qora logo.png faylini shu papkaga qoʻying:", "Положите чёрно-белый logo.png в папку:", "Put a black-and-white logo.png in:"),
                config::dir().display()
            )
            .into()
        });
        self.render_receipt_preview();
    }

    /// Any field changed: save, then redraw the preview a moment later.
    fn receipt_changed(self: &Rc<Self>) {
        let ui = self.ui();
        let r = ui.global::<ReceiptEditor>();
        {
            let mut s = self.settings.borrow_mut();
            let d = &mut s.receipt;
            d.title = r.get_title().trim().to_string();
            d.lines = r.get_lines().to_string();
            d.logo = r.get_logo();
            d.thanks = r.get_thanks().trim().to_string();
            d.footer = r.get_footer().to_string();
            d.qr = r.get_qr();
            d.qr_data = r.get_qr_data().trim().to_string();
            d.qr_caption = r.get_qr_caption().trim().to_string();
            d.coin_line = r.get_coin_line();
            d.big_number = r.get_big_number();
            d.scale = SIZES[(r.get_size().clamp(0, 2)) as usize];
        }
        self.show_cafe_name();
        // Typing is not written to the disk key by key: once a pause comes,
        // the design is saved and the preview drawn.
        let weak = Rc::downgrade(self);
        self.preview_soon.start(TimerMode::SingleShot, Duration::from_millis(180), move || {
            if let Some(app) = weak.upgrade() {
                if !app.settings.borrow().save() {
                    app.settings_not_saved();
                }
                app.render_receipt_preview();
            }
        });
    }

    /// Draws the sample receipt exactly as the first receipt printer would.
    fn render_receipt_preview(&self) {
        let printer = self
            .settings
            .borrow()
            .printers
            .iter()
            .find(|p| p.receipts)
            .map(|p| p.printer.clone())
            .unwrap_or_else(|| Printer::new(Connection::Folder { path: String::new() }, preset("generic-80").map_or_else(Profile::default, |p| p.profile)));
        let mut printer = printer;
        printer.profile.font_scale *= self.settings.borrow().receipt.scale;
        let sheet = self.sheet();
        // The sample's change: 4 000 so'm, or 2,50 TL in Istanbul.
        let change = if crate::brand::CURRENCY.cents { alpha_pos_core::Money(250) } else { alpha_pos_core::Money::from_sum(4_000) };
        let doc = receipts::receipt(&receipts::sample_order(), &sheet.context(Some(change), true));
        let bitmap = printer.preview(&doc);
        let rgba = bitmap.to_rgba();
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, bitmap.width, bitmap.height);
        self.ui().global::<ReceiptEditor>().set_preview(Image::from_rgba8(buffer));
    }
}

fn connection_ready(c: &Connection) -> bool {
    match c {
        Connection::Network { host, .. } => !host.is_empty(),
        Connection::Folder { path } => !path.is_empty(),
        _ => true,
    }
}

fn kind(c: &Connection) -> &'static str {
    match c {
        Connection::Network { .. } => "network",
        Connection::WindowsRaw { .. } | Connection::WindowsDriver { .. } => "windows",
        Connection::Usb { .. } => "usb",
        Connection::Serial { .. } => "serial",
        Connection::Device { .. } => "device",
        Connection::Folder { .. } => "folder",
    }
}

/// "80 mm · 576" (paper roll and dots per line).
fn paper(profile: &Profile) -> String {
    let mm = profile.printable_mm();
    let roll = if mm >= 64.0 {
        "80 mm"
    } else if mm >= 44.0 {
        "58 mm"
    } else {
        ""
    };
    if roll.is_empty() { format!("{mm:.0} mm · {}", profile.width_dots) } else { format!("{roll} · {}", profile.width_dots) }
}

/// "Network 192.168.1.87:9100 · Xprinter XP-80".
fn summary(printer: &Printer) -> String {
    let model = printer.profile.matching_preset().and_then(preset).map(|p| p.name.to_string()).unwrap_or_else(|| paper(&printer.profile));
    format!("{} · {model}", printer.connection)
}

fn roles(setup: &PrinterSetup) -> String {
    let mut out = Vec::new();
    if setup.receipts {
        out.push(tr("Chek", "Чеки", "Receipts").to_string());
    }
    if setup.kitchen {
        out.push(tr("Oshxona", "Кухня", "Kitchen").to_string());
    }
    if setup.drawer {
        out.push(tr("Pul qutisi", "Денежный ящик", "Cash drawer").to_string());
    }
    if setup.copies > 1 {
        out.push(format!("×{}", setup.copies));
    }
    out.join(", ")
}

fn status_words(s: Status) -> (&'static str, SharedString) {
    match s {
        Status::Ready => ("ready", tr("Tayyor", "Готов", "Ready")),
        Status::PaperLow => ("ready", tr("Qogʻoz kam", "Мало бумаги", "Paper low")),
        Status::PaperOut => ("problem", tr("Qogʻoz tugagan", "Нет бумаги", "Out of paper")),
        Status::CoverOpen => ("problem", tr("Qopqogʻi ochiq", "Открыта крышка", "Cover open")),
        Status::Offline => ("problem", tr("Oflayn", "Не в сети", "Offline")),
        Status::Unknown => ("unknown", tr("Ulangan", "Подключён", "Connected")),
    }
}
