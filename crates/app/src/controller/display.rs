//! The customer display on a second monitor. "Mirror" shows the customer
//! their order as it is built (and their Smart Coin card), then a thank-you
//! with the order number; "queue" is the hall board of order numbers being
//! prepared and ready. The window has its own globals, filled from here.

use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use alpha_pos_core::Money;
use alpha_pos_core::model::QueueBoard;
use alpha_pos_print::{Doc, RenderOptions};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};

use super::App;
use super::member::level_tone;
use crate::i18n::tr;
use crate::theme;
use crate::worker::{Lane, spawn};
use crate::{CustomerWindow, Display, DisplayLine, Theme};

#[derive(Default)]
pub(super) struct DisplayState {
    window: Option<CustomerWindow>,
    /// The window is on a second monitor right now.
    shown: bool,
    /// After "thank you", back to the order (or the welcome) a bit later.
    back: Timer,
    queue_tick: Timer,
    /// The hall board's clock (seconds, like Smart POS's flip clock).
    clock_tick: Timer,
    /// Looks for a monitor being plugged in or out.
    monitors_tick: Timer,
    /// Quick re-tries after opening: Windows may create the window a moment
    /// after show(), and only then can it go full screen.
    place_tries: u8,
    queue: QueueBoard,
    /// Ready numbers already announced; None before the first read.
    announced: Option<HashSet<String>>,
    /// Newly ready numbers still to fill the screen, one after another.
    to_announce: VecDeque<String>,
    takeover: Timer,
    /// A board read is running; another one is wanted after it.
    queue_busy: bool,
    queue_again: bool,
}

impl App {
    fn display_mode(&self) -> String {
        self.settings.borrow().customer_display.clone()
    }

    /// Opens, re-dresses or closes the second window to match Settings.
    pub(super) fn apply_customer_display(self: &Rc<Self>) {
        let mode = self.display_mode();
        if mode == "off" || std::env::var_os("ALPHA_POS_NO_SECOND_WINDOW").is_some() {
            let mut st = self.display.borrow_mut();
            if let Some(w) = st.window.take() {
                let _ = w.hide();
            }
            st.shown = false;
            st.queue_tick.stop();
            st.clock_tick.stop();
            st.monitors_tick.stop();
            return;
        }
        if self.display.borrow().window.is_none() {
            let Ok(window) = CustomerWindow::new() else {
                return;
            };
            crate::brand::dress_display(&window);
            // Alt+F4 on the customer screen does not close it; Settings does.
            window.window().on_close_requested(|| slint::CloseRequestResponse::KeepWindowShown);
            let mut st = self.display.borrow_mut();
            st.window = Some(window);
            st.shown = false;
        }
        if let Some(w) = self.display.borrow().window.as_ref() {
            let d = w.global::<Display>();
            d.set_mode(mode.clone().into());
            let design = self.settings.borrow().receipt.clone();
            d.set_brand(self.cafe_name().into());
            // Smart Coin's join QR is the receipt's QR text; elsewhere the
            // receipt's QR shows only while it is on.
            let join = if crate::brand::smart_coin() || design.qr { design.qr_data.trim().to_string() } else { String::new() };
            d.set_join_text(if join.is_empty() {
                SharedString::new()
            } else if crate::brand::smart_coin() {
                tr(
                    "Telefoningizni ayting yoki QR ni skanerlang — har xariddan tanga yigʻing",
                    "Назовите телефон или отсканируйте QR — копите монеты с каждой покупки",
                    "Tell us your phone or scan the QR: collect coins with every order",
                )
            } else if !design.qr_caption.trim().is_empty() {
                // The receipt's own words under its QR.
                design.qr_caption.trim().into()
            } else {
                tr("Telefoningiz bilan skanerlang", "Отсканируйте телефоном", "Scan it with your phone")
            });
            if !join.is_empty() {
                d.set_join_qr(qr(&join));
            }
        }
        self.dress_display();
        self.render_display();
        self.place_customer_window();
        let weak = Rc::downgrade(self);
        self.display.borrow().monitors_tick.start(TimerMode::Repeated, Duration::from_secs(30), move || {
            if let Some(app) = weak.upgrade() {
                app.place_customer_window();
            }
        });
        if mode == "queue" {
            let weak = Rc::downgrade(self);
            self.display.borrow().queue_tick.start(TimerMode::Repeated, Duration::from_secs(4), move || {
                if let Some(app) = weak.upgrade() {
                    app.refresh_queue_board();
                }
            });
            let weak = Rc::downgrade(self);
            self.display.borrow().clock_tick.start(TimerMode::Repeated, Duration::from_secs(1), move || {
                if let Some(app) = weak.upgrade() {
                    app.tick_board_clock();
                }
            });
            self.tick_board_clock();
            self.refresh_queue_board();
        } else {
            self.display.borrow().clock_tick.stop();
        }
    }

    /// Date, weekday, HH:MM:SS and "nobody signed in" on the hall board.
    fn tick_board_clock(&self) {
        let st = self.display.borrow();
        let Some(w) = st.window.as_ref() else { return };
        let d = w.global::<Display>();
        let secs = super::local_secs();
        d.set_hh(format!("{:02}", (secs / 3600) % 24).into());
        d.set_mm(format!("{:02}", (secs / 60) % 60).into());
        d.set_ss(format!("{:02}", secs % 60).into());
        let (date, weekday) = super::board_date();
        d.set_date(date.into());
        d.set_weekday(weekday.into());
        d.set_brand_upper(self.cafe_name().to_uppercase().into());
        d.set_standby(self.s.borrow().user.is_none());
    }

    /// The second window wears the same look as the till.
    pub(super) fn dress_display(&self) {
        let st = self.display.borrow();
        let Some(w) = st.window.as_ref() else { return };
        let s = self.settings.borrow();
        let hour = ((super::local_secs() / 3600) % 24) as u32;
        let palette = theme::resolve(theme::Look::from_name(&s.look), theme::parse_rgb(&s.accent), hour);
        theme::set_palette(&w.global::<Theme>(), &palette);
    }

    /// The order on the ticket, as the customer sees it.
    pub(super) fn render_display(&self) {
        let st = self.display.borrow();
        let Some(w) = st.window.as_ref() else { return };
        let d = w.global::<Display>();
        d.set_clock(super::clock_now().into());
        if d.get_state() == "paid" {
            return;
        }
        let s = self.s.borrow();
        let t = &s.ticket;
        if t.is_empty() {
            d.set_state("idle".into());
        } else {
            d.set_state("order".into());
            d.set_lines(ModelRc::new(VecModel::from(
                t.lines.iter().map(|l| DisplayLine { name: l.name.clone().into(), qty: l.qty as i32, total: l.total().display().into() }).collect::<Vec<_>>(),
            )));
            let discount = t.subtotal() - t.total();
            d.set_discount(if discount > Money::ZERO { (-discount).display().into() } else { SharedString::new() });
            d.set_total(t.total().display().into());
            d.set_items(format!("{} {}", t.units(), tr("ta", "шт", "items")).into());
        }
        match s.member.as_ref().and_then(|m| m.coins.as_ref().filter(|c| c.found).map(|c| (m, c))) {
            Some((m, c)) => {
                let level = c.effective_level.as_ref().or(c.level.as_ref());
                d.set_member(true);
                d.set_member_name(c.name.clone().or_else(|| m.client.as_ref().and_then(|x| x.name.clone())).unwrap_or_else(|| "Smart Coin".into()).into());
                d.set_member_level(level.map(|l| l.name.clone()).unwrap_or_default().into());
                d.set_member_tone(level_tone(level.map_or(0, |l| l.index)));
                d.set_member_balance(Money::from_sum(c.balance).display().into());
            }
            None => d.set_member(false),
        }
    }

    /// "Thank you, your number is 128", then back to the next order.
    pub(super) fn display_paid(self: &Rc<Self>, number: &str, change: Money) {
        {
            let st = self.display.borrow();
            let Some(w) = st.window.as_ref() else { return };
            let d = w.global::<Display>();
            d.set_state("paid".into());
            d.set_paid_number(number.into());
            d.set_paid_change(if change > Money::ZERO { change.display().into() } else { SharedString::new() });
        }
        let weak = Rc::downgrade(self);
        self.display.borrow().back.start(TimerMode::SingleShot, Duration::from_secs(8), move || {
            if let Some(app) = weak.upgrade() {
                if let Some(w) = app.display.borrow().window.as_ref() {
                    w.global::<Display>().set_state("idle".into());
                }
                app.render_display();
            }
        });
    }

    /// Nobody is signed in: the hall board shows no stale numbers.
    pub(super) fn clear_queue_board(&self) {
        let mut st = self.display.borrow_mut();
        st.to_announce.clear();
        st.announced = None;
        if let Some(w) = st.window.as_ref() {
            let d = w.global::<Display>();
            d.set_preparing(ModelRc::default());
            d.set_ready(ModelRc::default());
            d.set_takeover(SharedString::new());
        }
    }

    pub(super) fn refresh_queue_board(self: &Rc<Self>) {
        if self.display_mode() != "queue" {
            return;
        }
        if self.s.borrow().user.is_none() {
            // Nobody signed in: an empty board, not yesterday's numbers.
            if let Some(w) = self.display.borrow().window.as_ref() {
                let d = w.global::<Display>();
                d.set_preparing(ModelRc::default());
                d.set_ready(ModelRc::default());
            }
            return;
        }
        // One read at a time; a burst of live events makes one more read.
        {
            let mut st = self.display.borrow_mut();
            if st.queue_busy {
                st.queue_again = true;
                return;
            }
            st.queue_busy = true;
        }
        let till = self.till();
        let weak = Rc::downgrade(self);
        spawn(
            Lane::Side,
            move || till.client_display(),
            move |res| {
                let Some(app) = weak.upgrade() else { return };
                let again = {
                    let mut st = app.display.borrow_mut();
                    st.queue_busy = false;
                    std::mem::take(&mut st.queue_again)
                };
                if again {
                    let weak = Rc::downgrade(&app);
                    slint::Timer::single_shot(Duration::from_millis(400), move || {
                        if let Some(app) = weak.upgrade() {
                            app.refresh_queue_board();
                        }
                    });
                }
                let Ok(mut board) = res else { return };
                // A Telegram order's number is its customer's (from its note):
                // the board's order list knows it; the queue has the till's.
                {
                    let known = app.order_numbers();
                    for o in board.processing.iter_mut().chain(board.finished.iter_mut()) {
                        if let Some(n) = known.get(&o.id) {
                            o.display_id = Some(serde_json::Value::String(n.clone()));
                        }
                    }
                }
                {
                    let st = app.display.borrow();
                    if let Some(w) = st.window.as_ref() {
                        let d = w.global::<Display>();
                        let numbers = |list: &[alpha_pos_core::model::QueueOrder]| {
                            ModelRc::new(VecModel::from(list.iter().take(24).map(|o| SharedString::from(board_number(&o.number()))).collect::<Vec<_>>()))
                        };
                        d.set_preparing(numbers(&board.processing));
                        d.set_ready(numbers(&board.finished));
                        d.set_clock(super::clock_now().into());
                    }
                }
                let ready: HashSet<String> = board.finished.iter().map(|o| o.number()).collect();
                {
                    let mut st = app.display.borrow_mut();
                    // In the order the board lists them.
                    let fresh: Vec<String> = match st.announced.as_ref() {
                        Some(seen) => board.finished.iter().map(|o| o.number()).filter(|n| !seen.contains(n)).collect(),
                        None => Vec::new(),
                    };
                    for n in fresh {
                        if st.to_announce.len() < 6 && !st.to_announce.contains(&n) {
                            st.to_announce.push_back(n);
                        }
                    }
                    st.announced = Some(ready);
                    st.queue = board;
                }
                app.announce_next();
            },
        );
    }
}

impl App {
    /// "Order 128 is ready": each newly ready number fills the hall screen
    /// for a moment, one after another.
    fn announce_next(self: &Rc<Self>) {
        let number = {
            let mut st = self.display.borrow_mut();
            if st.takeover.running() {
                return; // the one on screen finishes first
            }
            let Some(number) = st.to_announce.pop_front() else { return };
            let Some(w) = st.window.as_ref() else {
                st.to_announce.clear();
                return;
            };
            w.global::<Display>().set_takeover(board_number(&number).into());
            number
        };
        log::info!("hall board: #{number} is ready");
        {
            let s = self.settings.borrow();
            if s.sounds && s.sound_ready {
                crate::sound::ready(s.sound_volume as usize);
            }
        }
        let weak = Rc::downgrade(self);
        self.display.borrow().takeover.start(TimerMode::SingleShot, Duration::from_millis(2500), move || {
            let Some(app) = weak.upgrade() else { return };
            if let Some(w) = app.display.borrow().window.as_ref() {
                w.global::<Display>().set_takeover(SharedString::new());
            }
            // A short pause, then the next one.
            let weak = Rc::downgrade(&app);
            slint::Timer::single_shot(Duration::from_millis(400), move || {
                if let Some(app) = weak.upgrade() {
                    app.announce_next();
                }
            });
        });
    }

    /// The customer window lives on a monitor other than the till's: shown
    /// full screen there when one is plugged in, hidden when there is none
    /// (it never covers the till), and shown again if it was closed. Checked
    /// on every settings change and every 30 seconds.
    fn place_customer_window(&self) {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::window::Fullscreen;
        // Which monitor is free: one the till is not on.
        let target = self.ui().window().with_winit_window(|till| {
            let here = till.current_monitor();
            till.available_monitors().find(|m| Some(m) != here.as_ref())
        });
        let mut st = self.display.borrow_mut();
        let Some(w) = st.window.as_ref().map(|w| w.clone_strong()) else { return };
        match target {
            // Not a desktop window (the headless drive): just show it.
            None => {
                if !st.shown {
                    let _ = w.show();
                    st.shown = true;
                }
            }
            Some(None) => {
                if st.shown {
                    let _ = w.hide();
                    st.shown = false;
                    log::info!("customer display hidden: there is no second monitor");
                }
            }
            Some(Some(monitor)) => {
                let fresh = !st.shown || !w.window().is_visible();
                let (pos, size) = (monitor.position(), monitor.size());
                if fresh {
                    // On the second monitor, edge to edge, before it first
                    // appears: it never shows up as a window on the till's
                    // screen that someone has to drag across by hand.
                    w.window().set_position(slint::PhysicalPosition::new(pos.x, pos.y));
                    w.window().set_size(slint::PhysicalSize::new(size.width, size.height));
                    let _ = w.show();
                    st.shown = true;
                    st.place_tries = 0;
                    log::info!("customer display on {}", monitor.name().unwrap_or_else(|| "the second monitor".into()));
                }
                let placed = w
                    .window()
                    .with_winit_window(|cw| {
                        if cw.current_monitor().as_ref() != Some(&monitor) || cw.fullscreen().is_none() {
                            cw.set_outer_position(pos);
                            cw.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor.clone()))));
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(false);
                // Not there yet (the window is created a moment after show(),
                // or Windows moved it): try again shortly, a few times.
                let again = !placed && st.place_tries < 8;
                if again {
                    st.place_tries += 1;
                }
                drop(st);
                if again && let Some(app) = super::with_self(self) {
                    let weak = Rc::downgrade(&app);
                    slint::Timer::single_shot(Duration::from_millis(400), move || {
                        if let Some(app) = weak.upgrade() {
                            app.place_customer_window();
                        }
                    });
                }
                if fresh {
                    // The keyboard and the scanner stay with the till.
                    self.ui().window().with_winit_window(|till| till.focus_window());
                }
            }
        }
    }
}

pub(super) fn qr(text: &str) -> Image {
    let mut doc = Doc::new();
    doc.qr(text.to_string(), 100);
    let bitmap = alpha_pos_print::render(&doc, &RenderOptions { width_dots: 240, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
    let rgba = bitmap.to_rgba();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, bitmap.width, bitmap.height))
}

/// "7" -> "07", as Smart POS showed order numbers on the hall board.
fn board_number(n: &str) -> String {
    if n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()) { format!("0{n}") } else { n.to_string() }
}

#[cfg(test)]
mod board_tests {
    #[test]
    fn numbers_are_padded_like_smart_pos() {
        assert_eq!(super::board_number("7"), "07");
        assert_eq!(super::board_number("42"), "42");
        assert_eq!(super::board_number("128"), "128");
        assert_eq!(super::board_number("A3"), "A3");
    }
}
