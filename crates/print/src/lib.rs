//! Receipt printing for Alpha POS that works with any receipt printer.
//!
//! A receipt is described once as a [`Doc`] (text, rows of columns, rules,
//! gaps, pictures, QR codes, cuts) without knowing the printer. It is then
//! drawn as a 1-bit picture with the embedded Onest fonts, so Uzbek (Latin
//! with ʻ, and Cyrillic with Қ Ғ Ҳ Ў) and Russian text, the layout and the logo
//! look identical on every printer whatever its built-in fonts and code pages.
//! The picture is sent in the command language the printer speaks
//! ([`Language`]): ESC/POS raster, old ESC/POS column graphics, Star line
//! mode, or through the Windows driver of any printer. A text mode (ESC/POS
//! with a CP866/CP1251 code page) exists for impact kitchen printers such as
//! the Epson TM-U220, where pictures print slowly.
//!
//! ```
//! use alpha_pos_print::{Cell, Connection, Doc, Job, Printer, Style, preset};
//!
//! let mut doc = Doc::new();
//! doc.text("SMART FOOD", Style::NORMAL.xlarge().heavy().center())
//!     .row(
//!         vec![Cell::fill("Lavash tovuqli katta"), Cell::fit("2 × 32\u{a0}000"), Cell::fit("64\u{a0}000").right()],
//!         Style::NORMAL,
//!     )
//!     .rule(Default::default())
//!     .pair("JAMI", "64\u{a0}000 soʻm", Style::NORMAL.large().heavy())
//!     .qr("https://ofd.soliq.uz/check?t=1", 40);
//!
//! let profile = preset("xprinter-80").expect("built-in preset").profile;
//! let printer = Printer::new(Connection::Network { host: "192.168.1.87".into(), port: 9100 }, profile);
//! let picture = printer.preview(&doc); // exactly what will print
//! assert_eq!(picture.width, 576);
//! let bytes = printer.encode(&doc, &Job::default()); // what goes over the wire
//! assert!(bytes.starts_with(&[0x1B, b'@']));
//! // From a worker thread: printer.print(&doc, &Job { open_drawer: true, ..Job::default() })?;
//! ```
//!
//! Pieces:
//! - [`doc`]: the receipt model ([`Doc`], [`Block`], [`Style`], [`Cell`], [`Gray`]).
//! - [`raster`]: drawing a document ([`render`], [`render_parts`], [`Bitmap`]).
//! - [`profile`]: printer settings and the built-in [`presets`].
//! - [`connection`]: where the printer is ([`Connection`]).
//! - [`printer`]: preview, encode, print, cash drawer, status ([`Printer`]).
//! - [`discover`](mod@discover): finding printers ([`discover()`]).
//! - [`testpage`]: the printer test page ([`test_page`]).
//! - [`codepage`]: CP866 / CP1251 encoding and transliteration (text mode).
//!
//! Everything blocks and uses plain threads and sockets (no async runtime):
//! call [`Printer::print`] from a worker thread, one thread per printer.

pub mod codepage;
pub mod connection;
pub mod discover;
pub mod doc;
pub mod printer;
pub mod profile;
pub mod raster;
pub mod testpage;

mod dither;
mod encode;
mod font;
mod layout;
mod qr;
mod status;
mod transport;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use connection::Connection;
pub use discover::{DiscoverOptions, Found, discover, guess_preset};
pub use doc::*;
pub use printer::{ErrorKind, Job, PrintError, Printer, Status};
pub use profile::{CodeTable, Codepage, Cut, Drawer, DrawerPin, Language, Preset, Profile, preset, presets};
pub use raster::{Bitmap, RenderOptions, render, render_parts};
pub use testpage::test_page;
