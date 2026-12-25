# Alpha POS — the cashier till

A native Rust rewrite of the Smart POS cashier app (Electron, Vue). It talks
to the Alpha POS till server on the branch LAN and runs smoothly on weak
Windows PCs.

- One 25–30 MB `.exe`. It needs no browser engine or runtime, and its fonts,
  icons and translations are built in.
- The UI uses [Slint](https://slint.dev). It draws on the GPU, or entirely
  in software on PCs without working OpenGL.
- Languages: Uzbek (Latin), Russian, English and Turkish.

## What it does

- **Order entry**:
  - menu with categories and search that finds Cyrillic and Latin spellings
    of a dish;
  - dish notes with one-tap chips ("Piyozsiz", "Achchiq"…), dine-in,
    takeaway and delivery (customer, address, comment);
  - the on-screen keyboard (Uzbek Latin, Russian, Uzbek Cyrillic, English,
    Turkish Q).
- **Payment**:
  - split tenders, cash change, discount codes;
  - a retry after a lost answer never charges twice;
  - only cash may be more than what is due.
- **Smart Coin loyalty** (Smart Food's build only):
  - the member QR is scanned on any screen, even with a Russian keyboard
    layout; a member can also be found by phone or by the 11 digits under
    their QR;
  - the member card shows level, coins and gifts;
  - level perks: member price of the day, free sauce, drink upsize;
  - gift codes and the Coffee Club;
  - the phone goes on the order, so coins are credited.
- **Orders board**:
  - today's orders, live from the till's socket;
  - accept QR orders, mark ready, hand over, pay, edit, assign a courier;
  - cancel and refund with a reason.
- **Shift**: live totals, payments by method, pay-outs from the drawer, and
  closing with a blind count. Unpaid orders block the close, with a
  shortcut to them.
- **Printing on any printer**:
  - receipts are drawn as 1-bit images, so Uzbek and Russian always print
    right;
  - they are sent as ESC/POS raster, ESC/POS column images, ESC/POS text
    with code pages (impact kitchen printers), Star line mode, or through
    the Windows driver of any printer;
  - connections: USB with or without a driver, network (9100), COM and
    Bluetooth, Windows queues, or a folder (virtual printer);
  - customer receipt, bill, kitchen tickets by category, shift report, cash
    drawer, and the till's queue of Telegram orders;
  - a receipt designer with a live preview.
- **Customer history**: with a caller or a member, the order count, the
  usual dishes (tap to add) and "repeat the last order".
- **Operator phones**: the cafe's Android operator app pairs by QR, with the
  same protocol, ports and pairing file as Smart POS. A caller pops up with
  their Smart Coin card and open orders, and "New order" puts their phone on
  the ticket.
- **Kitchen screen**: the cook queue as tickets (⚡ priority first, colour by
  waiting time). Tap a dish when it is ready, or bump the whole order.
- **Customer display** on a second monitor:
  - Mirror mode: the ticket as it is built, the member's card, then a thank
    you with the order number;
  - Queue mode: preparing and ready numbers, for the hall TV.
- **Settings**:
  - looks (Day, Night, Saffron, Auto), accent colour, density, text size;
  - motion (off for weak PCs), and drawing without the graphics card for
    old drivers (the app also switches to it by itself);
  - menu columns, order-type names;
  - printers, receipt, screens, till connection, language, PIN length,
    updates.
- **Owner reports in Telegram**:
  - a private bot, linked to the owner by a one-time QR;
  - answers /today, /yesterday, /week, /cashiers, /orders, /export (CSV)
    and /status;
  - sends the finished business day (07:00–03:00) every morning.
- **Status page** (Settings → Status): the till, session, live updates,
  licence, printers, phones, reports and updates, checked in one go.
- **Licence gate**: one calm screen while the till refuses because of its
  licence. It re-checks every minute.
- **Updates**: the app reads a manifest from an address set in Settings.
  The download is checked against its SHA-256, then the installer runs
  silently and starts the new version.

## Layout

```
crates/core    money, scans (QR, Damm check, keyboard layouts), the ticket,
               tenders, till data shapes, time
crates/api     the till's HTTP API and its live socket (blocking, std threads)
crates/print   receipts as documents -> 1-bit images -> any printer
crates/link    the operator-phone LAN link (WebSocket + UDP discovery)
crates/reports the owner's Telegram report bot (pairing, commands, daily report)
crates/app     the Slint UI and its controller (one module per screen)
crates/setup   the Windows installer (its own workspace; see below)
ui/            Slint screens and components; lang/ the uz/ru catalogs
tools/         icons, translations, Windows build and installer scripts
docs/          FEATURES.md (vs Smart POS), ROLLOUT.md (pilot checklist),
               research notes on the old app and the till API, screenshots
```

## Build and run

Development on Linux (Rust 1.92 or newer):

```sh
cargo build -p alpha-pos
ALPHA_POS_SERVER=http://192.168.1.20:8000 ./target/debug/alpha-pos
cargo test --workspace
```

The Windows `.exe` and installer, cross-built on Linux with an isolated
toolchain in `~/.local/share/alpha-pos-toolchain`:

```sh
tools/build-windows.sh       # dist/windows/alpha-pos.exe
tools/build-installer.sh     # dist/windows/AlphaPOS-Setup-<version>.exe
```

### One build per cafe: brand kits

Each cafe gets its own build, picked at build time with
`ALPHA_POS_BRAND_KIT` (`crates/app/src/brand.rs`). Without it the build is
Smart Food's, exactly as before.

```sh
tools/build-installer.sh                              # Smart Food: dist/windows/AlphaPOS-Setup-<version>.exe
ALPHA_POS_BRAND_KIT=shehir tools/build-installer.sh   # Şehir Cafe: dist/windows/SehirCafe-AlphaPOS-Setup-<version>.exe
ALPHA_POS_BRAND_KIT=sultan tools/build-installer.sh   # Sultan Tandir: dist/windows/SultanTandir-AlphaPOS-Setup-<version>.exe
ALPHA_POS_BRAND_KIT=shehir CARGO_TARGET_DIR=target/shehir cargo build -p alpha-pos   # Şehir, for development
```

A kit is everything that makes the till that cafe's:
- its screens: `ui/brand/<kit>.slint` (build.rs gives it to the UI as
  `@brand`): the logo on the sign-in panel, the top bar, the customer display
  and the hall board, the licence gate and Settings → About, and a start-up
  splash (Şehir: their logo builds itself, then hands over to the sign-in);
- its pictures: `assets/brand/<kit>/` (Şehir's from their brand kit with
  `tools/make-shehir-kit.py`, Sultan Tandir's round badge, icon and 1-bit
  receipt name from their logo with `tools/make-sultan-kit.py`), the receipt
  logo and the exe icon among them;
- its colours and looks (`theme::palette`), its name, its update channel
  (Şehir, Sultan: none) and whether it runs Smart Coin (only Smart Food: elsewhere no
  member, coin or gift appears and the till is never asked about them);
- its installer (`crates/setup/ui/kit-<kit>.slint`): name, colours, icon;
- its place (`brand.rs`): Sultan Tandir is in Istanbul, so its build keeps
  Istanbul time (UTC+3, `alpha_pos_core::time::set_utc_offset` at start-up),
  shows Turkish lira with kuruş ("7,50 TL"), reads +90 phones (05XX…, 5XX…,
  +90…), takes cash and card only (CASH "Nakit", CARD "Kart", whatever the
  till server lists), opens the delivery map on Istanbul and starts a fresh
  install in Turkish with the Turkish keyboard. The other kits are in
  Uzbekistan (UTC+5, so'm, +998, the till server's own methods), as before.

`tools/fake-till.py 18100 shehir` serves Şehir Cafe's menu for `--drive`
runs of their build; `tools/fake-till.py 18100 sultan` a bakery in Istanbul
(lira with kuruş, UTC+3, +90 phones).

### Any cafe, no build: brand packs

A **brand pack** (`docs/BRANDING.md`, contract in BRAND_PACK.md) dresses any
build as any restaurant at run time: a folder (or a `.alphabrand` ZIP) with
`brand.json` (name, colours, country, money, language, payments, receipt
texts, features, update channel) and the logo's pictures. The control
center's Brand Studio makes them; `assets/brand-packs/examples/demo-kafe/` is
a made-up example, and `tools/kit-to-pack.py` exports the three kits as packs.

- The till looks for one, in this order: `--brand-pack <pack>`,
  `ALPHA_POS_BRAND_PACK=<pack>`, then the pack the setup put in the settings
  folder (`%APPDATA%\AlphaPOS-Kassa\brand\`, Linux
  `$XDG_CONFIG_HOME/alpha-pos/brand/`; never for `--snapshot` and `--drive`).
  Nothing found: the build's kit, pixel for pixel as before
  (`tools/kit-regression.sh <kit>` checks that against `main`).
- Everything is checked at start-up (`crates/app/src/brand/`): a bad key or
  picture falls back on its own and is logged; only an unreadable pack (no
  brand.json, not JSON, a newer schema, over 8 MiB) is refused whole.
- The screens are data-driven (`ui/brand/pack.slint`): the sign-in panel, the
  top bar, the customer display, the hall board, the licence gate, About,
  the window's title and icon, and a splash (the mark on the main colour).
  The looks (light, night, charcoal) are derived from the pack's four colours
  with the same contrast rules as the kits' (`theme::derived`), light by
  default.
- The place: Uzbekistan and Turkey as the kits have them; another country
  brings its money (code, symbol, decimals, side), a fixed UTC offset, and
  phones as typed (E.164).
- `alpha-pos --snapshot <dir> --brand-pack <pack>` draws every screen and a
  receipt with the pack, and writes `brand-pack-report.txt` (its problems).

Natively on Windows, with no Visual Studio: Rust for the
`x86_64-pc-windows-gnullvm` host plus llvm-mingw (its clang links and builds
the C parts), kept in one folder with an `env.sh` that sets `RUSTUP_HOME`,
`CARGO_HOME`, `PATH` and the `CC`/`AR`/linker variables of that target:

```sh
. "$LOCALAPPDATA/alpha-pos-toolchain/env.sh"    # Git Bash
cargo build -p alpha-pos
```

The installer is per user (no admin rights) and puts the app in
`%LOCALAPPDATA%\Programs\Alpha POS`. It accepts these flags:
- `/S`: silent install;
- `/S --launch`: install, then start Alpha POS (used by self-update);
- `--uninstall [/S]`: removes the app but keeps the settings.

## Screen size

The screens are laid out for a 1100 × 800 window in Windows points, which
already carry the display scaling (a 1920 × 1080 laptop at 125 % is
1536 × 864 points). The window's zoom (`ui/app.slint`) follows the room it
really has, in both directions:
- up to 10 % more room than that draws at the design size, and the rest goes
  to more dishes, ticket lines and orders on screen;
- a bigger till draws a little bigger, by half of the extra room, up to 1.25×
  (a 1920 × 1080 till at 100 % draws at 1.12×);
- a smaller window draws smaller, down to 0.8×, instead of squeezing.

The owner's Spacing and Text size settings come on top, and the width
breakpoints (which labels the top bar has room for) move with all of it.
Before and after, at 1920 × 1080 with 125 % and 100 % scaling:
`docs/shots/fit/`.

## Testing without a screen

- `alpha-pos --snapshot <dir>` renders demo screens to PNG (and a receipt);
  `--brand-pack <pack>` renders them with a brand pack.
- `alpha-pos --drive <dir> <user> <pin>` runs the real app against a real
  till, with no display, and screenshots every step: login, menu, Cyrillic
  search, the scanner, payment, printing to a virtual printer, the board,
  settings, a fake operator phone, the shift, the kitchen screen and the
  customer display.
  - Set `ALPHA_POS_LINK_BIND=127.0.0.1` to keep the phone link off the LAN.
  - It needs a sandbox till: it creates orders. `tools/fake-till.py` is one
    for a PC with no till (demo data in memory; every PIN is 1234):
    `python tools/fake-till.py 18100`, then
    `ALPHA_POS_SERVER=http://127.0.0.1:18100`.
- Both take `--size 1920x1080` (screen pixels) and `--scale 1.25` (the
  Windows display scaling), so a shot shows exactly what that screen shows.

## Settings

- **Where they live:** settings are per PC, in
  `%APPDATA%\AlphaPOS-Kassa\settings.json` (Linux:
  `$XDG_CONFIG_HOME/alpha-pos/`).
- **Logo:** put a black-and-white `logo.png` next to it and the receipt
  prints it.
- **Phone pairing:** kept where Smart POS kept it,
  `%PROGRAMDATA%\AlphaPOS\operator-link.json`, so paired phones keep working.
