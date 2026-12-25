//! Settings: looks, accent, density, text size, motion, menu layout, the
//! till connection, language and what this PC is. Every change applies at
//! once and is saved to settings.json.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use alpha_pos_api::Till;
use alpha_pos_core::model::OrderType;
use slint::{ComponentHandle, ModelRc, SharedString, TimerMode, VecModel};

use super::App;
use crate::config::{self, Settings};
use crate::i18n::{self, tr};
use crate::menu::Menu;
use crate::theme::{self, Look};
use crate::worker::{Lane, spawn};
use crate::{AppWindow, Keyboard, Login, LookData, OrderState, Prefs};

const DENSITY: [f32; 3] = [0.88, 1.0, 1.15];
const TEXT_SIZE: [f32; 4] = [0.9, 1.0, 1.1, 1.25];
const MOTION: [f32; 3] = [1.0, 0.6, 0.0];
const LANGUAGES: [&str; 4] = ["uz", "ru", "en", "tr"];
/// The on-screen keyboard's layouts (ui/components/keyboard.slint), the last one Turkish.
const KEYBOARD_LAYOUTS: i32 = 5;
const TURKISH_KEYBOARD: i32 = 4;
const PIN_LENGTHS: [u32; 3] = [4, 5, 6];

pub(super) fn bind(app: &Rc<App>, ui: &AppWindow) {
    let p = ui.global::<Prefs>();
    p.set_version(format!("v{}", env!("CARGO_PKG_VERSION")).into());
    p.set_config_path(config::path().display().to_string().into());
    on!(app, p, on_pick_section, |app, i| {
        app.ui().global::<Prefs>().set_section(i);
        if i >= super::server::FIRST {
            app.server_opened(i);
        }
    });
    on!(app, p, on_pick_look, |app, key| app.change(|s| s.look = key.to_string()));
    on!(app, p, on_pick_accent, |app, i| app.change(|s| {
        s.accent = usize::try_from(i).ok().and_then(|i| theme::accents().get(i).copied()).map(theme::rgb_text).unwrap_or_default();
    }));
    on!(app, p, on_set_density, |app, i| app.change(|s| s.density = DENSITY[(i as usize).min(2)]));
    on!(app, p, on_set_text_size, |app, i| app.change(|s| s.font_scale = TEXT_SIZE[(i as usize).min(3)]));
    on!(app, p, on_set_motion, |app, i| app.change(|s| s.motion = MOTION[(i as usize).min(2)]));
    on!(app, p, on_set_columns, |app, i| app.change(|s| s.columns = if i <= 0 { 0 } else { i as u32 + 2 }));
    on!(app, p, on_set_hide_free, |app, on| {
        app.change(|s| s.hide_free_products = on);
        app.rebuild_menu();
    });
    on!(app, p, on_set_default_type, |app, i| app.change(|s| s.default_order_type = type_name(i).into()));
    on!(app, p, on_set_customer_display, |app, i| {
        app.change(|s| s.customer_display = ["off", "mirror", "queue"][(i as usize).min(2)].into());
        app.apply_customer_display();
    });
    on!(app, p, on_set_device_role, |app, i| {
        // A kitchen screen starts on the dark look (high contrast across the
        // kitchen); back to a till, the till's look returns. Any look can
        // still be picked in Appearance.
        app.change(|s| {
            let kitchen = i == 1;
            if kitchen && s.role != "kitchen" {
                s.till_look = s.look.clone();
                if s.look != "night" {
                    s.look = "night".into();
                }
            } else if !kitchen && s.role == "kitchen" && !s.till_look.is_empty() {
                s.look = std::mem::take(&mut s.till_look);
            }
            s.role = if kitchen { "kitchen" } else { "till" }.into();
        });
        app.apply_role();
    });
    on!(app, p, on_set_sound_online, |app, on| app.change(|s| s.sound_online = on));
    on!(app, p, on_set_sound_kitchen, |app, on| app.change(|s| s.sound_kitchen = on));
    on!(app, p, on_set_sound_ready, |app, on| app.change(|s| s.sound_ready = on));
    on!(app, p, on_set_sound_volume, |app, i| {
        app.change(|s| s.sound_volume = i.clamp(0, 2) as u8);
        crate::sound::chime(i.clamp(0, 2) as usize);
    });
    on!(app, p, on_test_sound, |app, which| {
        let level = app.settings.borrow().sound_volume as usize;
        match which {
            1 => crate::sound::kitchen(level),
            2 => crate::sound::ready(level),
            _ => crate::sound::chime(level),
        }
    });
    on!(app, p, on_check_server, |app, text| app.change_server(&text));
    on!(app, p, on_set_device_name, |app, name| app.change(|s| s.device_name = name.trim().to_string()));
    on!(app, p, on_set_language, |app, i| {
        let lang = LANGUAGES[(i as usize).min(LANGUAGES.len() - 1)];
        app.change(|s| s.language = lang.into());
        // Turkish is typed with Turkish letters (ç ğ ı İ ö ş ü).
        if lang == "tr" {
            app.change(|s| s.keyboard_layout = TURKISH_KEYBOARD);
            app.ui().global::<Keyboard>().set_layout(TURKISH_KEYBOARD);
        }
        app.retranslate();
    });
    on!(app, p, on_set_pin_length, |app, i| app.change(|s| s.pin_length = PIN_LENGTHS[(i as usize).min(2)]));
    on!(app, p, on_set_keyboard, |app, on| app.change(|s| s.keyboard = on));
    on!(app, p, on_set_tile_style, |app, i| app.change(|s| s.tile_style = TILE_STYLES[(i as usize).min(2)].into()));
    on!(app, p, on_set_windowed, |app, windowed| {
        if !app.can_manage() {
            return;
        }
        app.change(|s| s.windowed = windowed);
        app.ui().window().set_fullscreen(!windowed);
    });
    on!(app, p, on_set_discount_cashiers, |app, on| {
        if !app.can_manage() {
            return;
        }
        app.change(|s| s.discounts.cashier_allowed = on);
        log::info!("discount policy: cashiers {}", if on { "may give discounts with the PIN" } else { "may not give discounts" });
    });
    on!(app, p, on_set_discount_pin, |app, pin| {
        let pin = pin.trim().to_string();
        if !app.can_manage() {
            return;
        }
        if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            app.toast(&tr("PIN — 4 ta raqam", "PIN — 4 цифры", "The PIN is 4 digits"), "bad");
            return;
        }
        app.change(|s| s.discounts.set_pin(&pin));
        log::info!("discount PIN changed");
        app.toast(&tr("Chegirma PIN saqlandi", "PIN для скидок сохранён", "Discount PIN saved"), "good");
    });
    on!(app, p, on_set_quick_cash, |app, text| {
        if !app.can_manage() {
            return;
        }
        let amounts = parse_amounts(&text);
        app.change(|s| s.quick_cash = amounts.clone());
        log::info!("quick cash amounts: {amounts:?}");
        app.render_prefs();
    });
    on!(app, p, on_set_sounds, |app, on| {
        app.change(|s| s.sounds = on);
        if on {
            crate::sound::chime(app.settings.borrow().sound_volume as usize);
        }
    });
    on!(app, p, on_set_software_drawing, |app, on| {
        app.change(|s| s.renderer = if on { "software" } else { "auto" }.into());
        app.toast(&tr("Keyingi ishga tushirishda qoʻllanadi", "Применится при следующем запуске", "Takes effect at the next start"), "");
    });
    on!(app, p, on_set_order_label, |app, i, text| {
        app.change(|s| {
            s.order_labels.resize(3, String::new());
            if let Some(slot) = s.order_labels.get_mut(i.clamp(0, 2) as usize) {
                *slot = text.trim().to_string();
            }
        });
        crate::i18n::set_order_labels(&app.settings.borrow().order_labels);
        app.render_order_types();
        app.render_board();
    });

    let keyboard = ui.global::<Keyboard>();
    on!(app, keyboard, on_key, |app, key| app.type_key(&key));
    on!(app, keyboard, on_layout_picked, |app, layout| {
        let mut s = app.settings.borrow_mut();
        s.keyboard_layout = layout.clamp(0, KEYBOARD_LAYOUTS - 1);
        s.save();
    });
    keyboard.set_layout(app.settings.borrow().keyboard_layout.clamp(0, KEYBOARD_LAYOUTS - 1));

    // "Auto" follows the clock.
    let weak = Rc::downgrade(app);
    app.look_tick.start(TimerMode::Repeated, Duration::from_secs(300), move || {
        if let Some(app) = weak.upgrade()
            && Look::from_name(&app.settings.borrow().look) == Look::Auto
        {
            app.apply_theme();
        }
    });
    app.apply_theme();
    app.render_prefs();
}

impl App {
    /// Changes the settings, saves them and shows the result everywhere.
    fn change(&self, edit: impl FnOnce(&mut Settings)) {
        let saved = {
            let mut s = self.settings.borrow_mut();
            edit(&mut s);
            s.save()
        };
        if !saved {
            self.settings_not_saved();
        }
        self.apply_theme();
        self.dress_display();
        let ui = self.ui();
        let s = self.settings.borrow();
        ui.global::<OrderState>().set_columns(s.columns as i32);
        ui.global::<Login>().set_pin_max(s.pin_length as i32);
        drop(s);
        self.render_prefs();
    }

    pub(super) fn apply_theme(&self) {
        let s = self.settings.borrow();
        let hour = ((super::local_secs() / 3600) % 24) as u32;
        let palette = theme::resolve(Look::from_name(&s.look), theme::parse_rgb(&s.accent), hour);
        let ui = self.ui();
        theme::apply_palette(&ui, &palette);
        theme::apply_feel(&ui, s.density, s.font_scale, s.motion);
        ui.global::<crate::Theme>().set_tile_style(TILE_STYLES.iter().position(|t| *t == s.tile_style).unwrap_or(0) as i32);
    }

    /// The Settings screen's values, from the saved settings.
    pub(super) fn render_prefs(&self) {
        let ui = self.ui();
        let p = ui.global::<Prefs>();
        let s = self.settings.borrow();
        p.set_discount_cashiers(s.discounts.cashier_allowed);
        p.set_sound_online(s.sound_online);
        p.set_sound_kitchen(s.sound_kitchen);
        p.set_sound_ready(s.sound_ready);
        p.set_sound_volume(s.sound_volume as i32);
        p.set_sounds_here(crate::sound::available());
        p.set_windowed(s.windowed);
        p.set_tile_style(TILE_STYLES.iter().position(|t| *t == s.tile_style).unwrap_or(0) as i32);
        p.set_discount_pin_set(s.discounts.has_pin());
        p.set_quick_cash(s.quick_cash.iter().map(|a| alpha_pos_core::Money::from_sum(*a).display()).collect::<Vec<_>>().join(", ").into());
        let look = Look::from_name(&s.look);
        let accent = theme::parse_rgb(&s.accent);
        let looks: Vec<LookData> = Look::ALL
            .iter()
            .map(|l| {
                let palette = theme::resolve(*l, accent, 12);
                LookData {
                    key: l.name().into(),
                    name: look_name(*l),
                    canvas: theme::hex(palette.canvas),
                    surface: theme::hex(palette.surface),
                    ink: theme::hex(palette.ink),
                    accent: theme::hex(palette.accent),
                    text: theme::hex(palette.text),
                }
            })
            .collect();
        p.set_looks(ModelRc::new(VecModel::from(looks)));
        p.set_look(look.name().into());
        let own = theme::palette(look.at(12)).accent;
        p.set_accents(ModelRc::new(VecModel::from(std::iter::once(own).chain(theme::accents()).map(theme::hex).collect::<Vec<_>>())));
        p.set_accent(accent.and_then(|a| theme::accents().iter().position(|c| *c == a)).map_or(-1, |i| i as i32));
        p.set_density(nearest(&DENSITY, s.density));
        p.set_text_size(nearest(&TEXT_SIZE, s.font_scale));
        p.set_motion(nearest(&MOTION, s.motion));
        p.set_columns(if s.columns >= 3 { (s.columns as i32 - 2).min(4) } else { 0 });
        p.set_hide_free(s.hide_free_products);
        p.set_default_type(match s.default_order_type.as_str() {
            "PICKUP" => 1,
            "DELIVERY" => 2,
            _ => 0,
        });
        p.set_customer_display(match s.customer_display.as_str() {
            "mirror" => 1,
            "queue" => 2,
            _ => 0,
        });
        p.set_device_role(i32::from(s.role == "kitchen"));
        p.set_server(s.server.trim_start_matches("http://").into());
        p.set_device_name(s.device_name.clone().into());
        p.set_language(LANGUAGES.iter().position(|l| *l == s.language).unwrap_or(0) as i32);
        p.set_pin_length(PIN_LENGTHS.iter().position(|l| *l == s.pin_length).unwrap_or(0) as i32);
        p.set_device_id(s.device_id.clone().into());
        p.set_keyboard(s.keyboard);
        p.set_software_drawing(s.renderer == "software");
        p.set_sounds(s.sounds);
        let mut labels = s.order_labels.clone();
        labels.resize(3, String::new());
        p.set_order_labels(ModelRc::new(VecModel::from(labels.into_iter().map(SharedString::from).collect::<Vec<_>>())));
        ui.global::<Keyboard>().set_enabled(s.keyboard);
        drop(s);
        p.set_can_manage(self.can("settings.manage"));
    }

    /// The on-screen keyboard types into whatever field has focus, exactly
    /// as a real keyboard would.
    fn type_key(&self, key: &str) {
        let text: SharedString = match key {
            "back" => slint::platform::Key::Backspace.into(),
            "enter" => slint::platform::Key::Return.into(),
            other => other.into(),
        };
        let ui = self.ui();
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
        // One capital, then back to small letters.
        let k = ui.global::<Keyboard>();
        if k.get_shift() && key.chars().count() == 1 {
            k.set_shift(false);
        }
    }

    /// The order type a new ticket starts as.
    pub(super) fn default_order_type(&self) -> OrderType {
        // An operator takes delivery orders by phone, nothing else.
        if self.is_operator() {
            return OrderType::Delivery;
        }
        match self.settings.borrow().default_order_type.as_str() {
            "PICKUP" => OrderType::Pickup,
            "DELIVERY" => OrderType::Delivery,
            _ => OrderType::Hall,
        }
    }

    /// Checks a new till address first; only a till that answers replaces
    /// the current one (and then the cashier signs in again there).
    pub(super) fn change_server(self: &Rc<Self>, text: &str) {
        let ui = self.ui();
        let p = ui.global::<Prefs>();
        let Some(server) = Settings::normalize_server(text) else {
            p.set_server_state("fail".into());
            p.set_server_note(tr("Manzil notoʻgʻri", "Неверный адрес", "That address is not valid"));
            return;
        };
        p.set_server_state("checking".into());
        p.set_server_note(tr("Tekshirilmoqda…", "Проверяем…", "Checking…"));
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
                let p = ui.global::<Prefs>();
                match res {
                    Ok((server, till)) => {
                        let moved = server != app.settings.borrow().server;
                        // An address on another PC makes this one a terminal.
                        app.change(|s| {
                            s.server = server.clone();
                            s.server_role = config::role_of(&server).into();
                        });
                        app.render_role();
                        p.set_server_state("ok".into());
                        p.set_server_note(tr("Kassa serveri javob berdi", "Сервер кассы отвечает", "The till server answers"));
                        if moved {
                            app.set_till(Arc::new(till));
                            ui.global::<Login>().set_server(server.trim_start_matches("http://").into());
                            app.toast(
                                &tr(
                                    "Yangi serverga ulanildi — qayta kiring",
                                    "Подключено к новому серверу — войдите снова",
                                    "Connected to the new till — please sign in again",
                                ),
                                "good",
                            );
                            app.signed_out();
                            app.check_server();
                        }
                    }
                    Err(e) => {
                        p.set_server_state("fail".into());
                        p.set_server_note(format!("{}: {e}", tr("Javob yoʻq", "Нет ответа", "No answer")).into());
                    }
                }
            },
        );
    }

    /// The language changed: screens switch by themselves; strings built in
    /// Rust are built again.
    fn retranslate(self: &Rc<Self>) {
        let lang = self.settings.borrow().language.clone();
        i18n::set_language(&lang);
        i18n::select_ui_language(&lang);
        // The cafe's own payment methods are named in the new language.
        if let Some(own) = crate::brand::payment_methods()
            && !self.s.borrow().methods.is_empty()
        {
            self.s.borrow_mut().methods = own;
        }
        self.render_order_types();
        self.render_ticket();
        self.render_board();
        self.render_prefs();
    }

    /// Rebuilds the menu from the catalogue already loaded (no till call).
    fn rebuild_menu(&self) {
        let hide_free = self.settings.borrow().hide_free_products;
        {
            let mut s = self.s.borrow_mut();
            let Some((cats, prods)) = s.catalog.clone() else {
                return;
            };
            let menu = Menu::new(cats, prods, hide_free);
            if !menu.categories.iter().any(|c| c.id == s.category) {
                s.category = menu.categories.first().map_or(crate::menu::ALL, |c| c.id);
            }
            s.menu = Some(menu);
        }
        self.render_categories();
        self.render_products();
    }

    /// Switches this PC between the till and the kitchen screen.
    pub(super) fn apply_role(self: &Rc<Self>) {
        self.apply_theme();
        self.render_prefs();
        self.show_role();
    }
}

fn type_name(i: i32) -> &'static str {
    match i {
        1 => "PICKUP",
        2 => "DELIVERY",
        _ => "HALL",
    }
}

/// How dishes look on the menu (Settings → Appearance).
const TILE_STYLES: [&str; 3] = ["card", "soft", "solid"];

fn look_name(look: Look) -> SharedString {
    match look {
        Look::Day => tr("Kunduzgi", "Дневная", "Day"),
        Look::Night => tr("Tungi", "Ночная", "Night"),
        // Şehir Cafe's and Sultan Tandir's third look is a light frame, Smart
        // Food's (and a brand pack's) a charcoal one.
        Look::Saffron if crate::brand::light_third_look() => tr("Yorugʻ", "Светлая", "Light"),
        Look::Saffron => tr("Koʻmir", "Уголь", "Charcoal"),
        Look::Auto => tr("Avto", "Авто", "Auto"),
    }
}

/// The index of the value closest to `v`.
fn nearest(values: &[f32], v: f32) -> i32 {
    values.iter().enumerate().min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs())).map_or(0, |(i, _)| i as i32)
}

/// "50 000, 100000; 200 000" → [50000, 100000, 200000]: whole so'm, in
/// order, no zeros or repeats, eight at most.
fn parse_amounts(text: &str) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for part in text.split([',', ';', '\n']) {
        let digits: String = part.chars().filter(char::is_ascii_digit).collect();
        if let Ok(n) = digits.parse::<i64>()
            && n > 0
            && n <= 99_999_999
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out.sort_unstable();
    out.truncate(8);
    out
}

#[cfg(test)]
mod amount_tests {
    use super::parse_amounts;

    #[test]
    fn typed_amounts_read_as_whole_sum() {
        assert_eq!(parse_amounts("50 000, 100000; 200\u{a0}000"), vec![50_000, 100_000, 200_000]);
        assert_eq!(parse_amounts("200 000, 50 000, 50 000, 0, abc"), vec![50_000, 200_000]);
        assert!(parse_amounts("").is_empty());
    }
}
