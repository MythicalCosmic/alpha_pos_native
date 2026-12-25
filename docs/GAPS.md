# Gaps found by the parity audits (2026-11-12)

Four read-only audits compared the inventory of Smart POS 0.0.17
(`docs/research/smart-pos-0.0.17-inventory.md`) with this app. This is the
merged list of what was missing or weaker. `[x]` = fixed and checked.

## Every day at the till

- [x] Receipt per order type: when sent / after payment / by hand; drinks-only orders never print by themselves.
- [x] Percent discount on the payment sheet, and the cashier PIN policy (Settings → Payments).
- [x] The discount-code field opens the on-screen keyboard.
- [x] Main window fills the screen (kiosk) on the primary monitor; closing asks while someone is signed in.
- [x] Customer display only on a real second monitor; follows monitors being plugged in or out; comes back if closed.
- [x] "Unpaid" on the board has no age limit (shift close shows every unpaid order).
- [x] Kitchen: a Ready tab, and a wrong bump can be undone.
- [x] Kitchen tickets show the order type and where the order came from.
- [x] A Clear button for the ticket (with a confirm).
- [x] An "All" entry on the category rail.
- [x] A caller's number can go onto the order being entered ("On this order" in the caller popup).
- [x] Typing a phone shows the returning customer (name, orders, last order) and their earlier addresses to tap.
- [x] The board shows the full phone number for delivery orders.
- [x] Cards: kept as separate Uzcard and Humo buttons and count rows (decided 2026-11-12: the till records them apart; the Z report lists both under "Cards").
- [x] Shift close is blind for cashiers (no expected cash before the count); managers see it.
- [x] The Telegram bot never repeats a warning to the owner; reports wait quietly for the till.

## Managers and owners

- [ ] Settings → Couriers: add a courier and show the login QR; a new QR for an existing courier.
- [x] Expenses: category and recipient required (with Amount / What for / To whom checks); a manager adds a category on the spot; staff and suppliers listed apart.
- [ ] Licence: the server's warning and message; checked again during the day; full details on the blocked screen.
- [ ] Updates: the address is manager-only; a failed install starts the old app again; the top-bar pill opens About.
- [x] Settings that change the business are manager-only (menu, order names, update address).
- [x] Settings text fields save without Enter.
- [x] The on-screen keyboard never hides the field being typed in Settings.
- [ ] Receipt: choose a logo file (PNG or JPG), remove it, no restart; per-part text sizes; feedback phone; QR handle line; restore defaults.
- [ ] Customer display: logo, name size, colours, open/preview.
- [x] Quick cash amounts can be set (Settings → Payments → Cash).
- [ ] First start takes over Smart POS's settings on that PC; settings export and import. (Done: a damaged settings file is kept as `.bak`.)
- [x] Operator phones stay on after switching from Smart POS.
- [ ] Telegram: token encrypted with Windows (DPAPI); confirm switch-off and unlink; copy the link, show when it expires; no double answers after a restart; safe CSV cells.
- [x] Connect screen: find the till on the network (UDP 8768, also in the first-run wizard and Till connection); a main till shows its server's start-up, with Details, before anyone signs in.
- [ ] An "Internet" chip when the internet is down.
- [x] The staff list reloads after sign-out.
- [x] Hall board: a welcome screen while nobody is signed in; every newly ready number gets its moment.

## Smaller

- [x] PIN errors in the cashier's language; "Nobody to sign in here" instead of loading forever.
- [x] Card methods fall back if `/payment-methods` fails.
- [x] Kitchen ticket grid: as many whole tickets as fit (auto), the rest a swipe away.
- [x] Board detail shows dish notes on lines with more than one.
- [x] Keyboard remembers its layout.
- [ ] A name typed for a new caller goes to the phones.
- [x] A chef signing in on a till PC gets the kitchen screen.

## Asked for on 2026-11-12 (beyond Smart POS)

- [x] Bill splitting: evenly between 2–8 guests or by dishes, each guest in their own method, with change.
- [x] Orders board as three columns (New, Preparing, Ready), cards for Unpaid and All, late orders marked.
- [x] The on-screen keyboard never hides Pay: the ordering screen shrinks above it; a sheet opening closes it.
- [x] Opening a shift is asked first ("Open a new shift?") instead of happening silently at sign-in.
- [x] A shift left open from an earlier working day is held up at sign-in, with "Close it now".
- [x] Closing step by step: unpaid check, blind count, a recount when the cash does not match, a note for a
      difference, the person's own PIN, then the result with the difference.
- [x] The top bar says what its buttons do: Close shift and Lock are labelled, and the name opens a menu
      (Lock, X report, Close shift).
- [x] Kitchen for a big wall screen: a ticket grid with rows, pages instead of swiping, dish totals to cook,
      keyboard / bump-bar keys, a dark high-contrast look on kitchen PCs.
- [x] X report (shift still open) and a full Z report at close: sales, payments with card types, order
      types and sources, discounts, refunds, pay-outs, the cash drawer (expected, counted, difference),
      best sellers, signatures.

## Bugs found by the defects audit (all fixed 2026-11-12)

A crash on a phone number with a Cyrillic letter; a crashed job leaving
"Paying…" stuck; duplicate orders from a double tap; late answers landing on
the next ticket; "+" taps lost; a Smart Coin member attached to the wrong
order; the Telegram morning-report spam; the print queue losing kitchen tickets
and printing twice; a damaged settings file wiping printers and the server
address; slow downloads holding up member scans; an "already paid" retry shown
with the wrong tenders; receipts printed twice or never after a type change;
expenses saved twice after a timeout; double reprints; dishes added to a sent
order never reaching the kitchen; the bot's stop freezing the till; the
receipt designer writing the disk on every key; phone pairing open to any
cashier; an unchecked till address; hidden read errors.
