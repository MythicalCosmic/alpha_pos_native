# Alpha POS (Rust) vs Smart POS 0.0.17

Features compared against the old app's inventory
(`docs/research/smart-pos-0.0.17-inventory.md`).

- **Status key:** ✅ done, 🔧 done differently, ⏳ not yet, ✖ dropped on purpose.
- **How "done" was checked:**
  - each item was driven end to end against a sandbox till holding a copy of
    production data (`alpha-pos --drive`);
  - the library crates have their own tests: 142 tests across the workspace.

| Area | Status | Notes |
|---|---|---|
| Login: staff picker, PIN, session | ✅ | PINs with a leading 0 now work (the old app sent the PIN as a number). |
| Till connection screen | ✅ | |
| Order entry: menu, categories, search | ✅ | The search folds Cyrillic to Latin. |
| Order types: hall, takeaway, delivery | ✅ | The type a new ticket starts as is set per PC. |
| Line notes | ✅ | One-tap chips plus free text, before the order is sent. |
| Customer and delivery panel | ✅ | Phone, name, address and comment. A typed phone shows a returning customer (name, orders, last order) and their earlier delivery addresses to tap; it is also looked up in Smart Coin. |
| Payment: split, change, discounts | ✅ | Part cash, part card; or the bill split evenly between 2–8 guests or by who had which dish, each guest in their own method with change. Percent discounts (cashiers need the manager PIN). Safe retry with an idempotency key. Removing a discount sends its id (the old app's money bug). |
| Secret-word discount | ✅ | The discount field takes a promo code, or else a secret word. |
| Orders board | ✅ | Three columns (New, Preparing, Ready) and a card grid for Unpaid and All; late orders marked. Live over the socket (the old app polled a stream that does not exist). Accept, ready, hand over, pay, edit, cancel or refund with a reason. |
| Couriers (delivery dispatch) | ✅ | New courier flow (`/api/couriers`). |
| Shift open and close | 🔧 | Opening is asked first ("Open a new shift?"); a shift left open from an earlier day is held up at sign-in. Closing goes step by step: unpaid orders (the till's own rule), a blind count (managers alone see the expected cash), a recount when the cash does not match, a note for a difference, the person's own PIN, then the difference. |
| X and Z reports | 🔧 | New: an X report any time (the shift stays open) and a full Z report at close: sales, payments with card types, order types and sources, discounts, refunds, pay-outs, expected and counted cash with the difference, best sellers, signature lines. |
| Expenses from the drawer | ✅ | As Smart POS: the amount, what for and to whom are required (three checks show what is missing); staff and suppliers are listed apart (a supplier pay-out lowers their balance); a manager adds a category on the spot. |
| Smart Coin | 🔧 | New: the old app had no Smart Coin at all. |
| Printing | 🔧 | Rebuilt: any printer, kitchen tickets by category, copies, cash drawer, test page with a width ruler, and a virtual printer. The old app supported one 80 mm printer. |
| Telegram receipt print queue | ✅ | Claim, print, then acknowledge, or report the failure. Telegram orders also get kitchen tickets, and so do QR orders once they are accepted. |
| Receipt designer | ✅ | Live preview drawn by the print engine. |
| Kitchen display | ✅ | Built for a wall screen: a grid of whole tickets (columns and rows as the screen allows; about 10 on a 1080p screen), pages with big ‹ › buttons instead of swiping, a "to cook" strip with dish totals across the orders, keys from a keyboard or bump bar (1–9 marks that ticket ready, arrows turn pages), and a dark high-contrast look on kitchen PCs (a switch). Cooking and Ready tabs (a wrong "ready" goes back), order type and source on each ticket, colour by waiting time. A kitchen PC lists the chefs to sign in; a chef signing in on a till gets the kitchen. Chef accounts need the till fix on branch `fix/chef-kitchen-access` (not released yet); until then the kitchen signs in as a manager. |
| Customer display | ✅ | Both the ticket mirror and the hall queue board. A newly ready number fills the hall screen for a moment, with a chime. |
| Sounds | ✅ | As Smart POS (a beep for each new kitchen order, a chime for ready orders on the hall board), plus a chime at the till for new Telegram or QR orders. A switch in Settings → Screens. |
| Customer history | 🔧 | New: the caller popup and the member card show order count and total spent, the usual dishes (tap to add), and "repeat the last order". |
| Operator phone link | ✅ | Same protocol 3, ports and pairing file as Smart POS. A caller's number goes onto a new order or the one being typed ("On this order"). Tested with a simulated phone, not yet a real one. |
| Licence gate | 🔧 | Blocks only when the till really refuses, re-checks every minute, and warns 7 days before the licence ends. |
| Network status and diagnostics | 🔧 | An online badge in the top bar, plus Settings → Status. It checks in one go the till's answer time, session, live updates, licence, each printer, the phones, the reports bot and the updates, to send to support. |
| In-app update | 🔧 | Releases are published at `https://pos.smartfood.work/alpha-pos/updates/` (the default address; a manager can change it in Settings). The app checks 20 s after start and every 6 hours; a manager installs with one tap: download, SHA-256 check, silent install, restart. |
| On-screen keyboard | ✅ | Uzbek Latin, Russian, Uzbek Cyrillic and English. It can be switched off. |
| Top bar | 🔧 | Labelled buttons: Close shift and Lock; the person's name opens a menu (Lock, X report, Close shift). Fits 1024 to 1920 wide in Uzbek and Russian. |
| On-screen keyboard and screens | 🔧 | The ordering and board screens shrink above the keyboard, so Pay stays in sight; any sheet that opens closes the keyboard. |
| Quick cash amounts | ✅ | The pay sheet offers the exact amount and the next round notes, or the amounts set in Settings → Payments → Cash. |
| Looks and customisation | 🔧 | Day ("Ember": light frame, orange), Night, Charcoal and Auto; any accent colour, density, text size, menu cards (white, soft or solid colour) and motion (off for weak PCs). The screens fit the window they get, in Windows points (display scaling included): a laptop at 125 % shows more dishes and ticket lines, not bigger ones; a big till grows a little (up to 1.25×); a small window shrinks (down to 0.8×) instead of squeezing. |
| Order-type labels | ✅ | The owner's own names for dine in, takeaway and delivery, on the buttons, the board and the receipts. |
| Weak or old graphics | 🔧 | GPU drawing by default. When the GPU window cannot open, the app switches to software drawing by itself and restarts. There is also a switch in Settings. |
| Telegram owner-report bot | 🔧 | Same bot, owner pairing, commands (/today /yesterday /week /cashiers /orders /export /status /help) and morning report, with the same Uzbek messages. Reports are worked out from the till's orders when asked, instead of a local archive kept in sync. Tested with a fake Telegram server, not with a real bot yet. |
| Settings pages for categories, products, users, roles and courier QR | ✖ | They called routes the till does not have, so they did not work in the old app either. Managed in the cloud panel. |
| Backup / sync page | ✖ | Handled by the till server and the cloud. |

## Backend limits found on the way

These are for a later till release.

- `/orders/chef-display` and the kitchen ready/unready routes refuse CHEF sessions:
  fixed and tested on branch `fix/chef-kitchen-access` of the till, not released.
- There is no way to check a PIN without signing in (which opens a shift and
  notifies): closing a shift checks the PIN against a hash kept in memory from
  the sign-in.
- There are no product photos or modifiers on the till.
- `/api/licensing/status` can say "blocked" on a till that does not enforce
  it, which is why the app checks with a real request.
