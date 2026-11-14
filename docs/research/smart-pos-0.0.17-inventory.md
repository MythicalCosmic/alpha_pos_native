# Smart POS 0.0.17: full inventory for the ground-up rewrite

- **Repo:** `~/Projects/otabek-smart-pos`, branch `main` at `87902cc` (2026-09-17, "release: live call list, POS roles and KDS order 0.0.17"), 137 commits, working tree clean.
- **Method:** read-only static reading of every file in `src/` and `src-electron/` (about 38,000 lines), plus the repo notes. No install, build, test or repo script was run. `.env` was not read.
- **Citations:** `path:line` refers to the repo at `87902cc`. **Verified** means read in the code. **Uncertain** means it depends on backend or runtime behaviour that cannot be confirmed from this repo.
- **Repo notes:** the notes in the repo were used as leads only. Where a note disagrees with the code, the code wins and the disagreement is called out. Example: `review-smart-pos-frontend.md` still describes `meta.requiresAdmin`, a `CashBoxPage` and an offline PIN login. None of these exist any more: routes use `meta.permissions`, the cash box became `ExpensesPage.vue`, and no `tryOfflineLogin` exists.

## 0. Architecture at a glance

**Stack.** Quasar 2 SPA with Vue 3 `<script setup>`, Pinia (two stores), axios, a hash router (`quasar.config.ts:46`) and Electron 39. The app ships as a Windows NSIS installer, appId `com.smartpos.app`, published to the public GitHub repo `otabek-2702/smart-pos-releases` (`quasar.config.ts:195-209`).

**Main native dependencies:**

| Dependency | Used for |
|---|---|
| `electron-store` | kv, settings and tweaks files |
| `electron-updater` | auto-update |
| `jimp` | bitmap work for receipts |
| `ws` | operator phone WebSocket server |
| `qrcode` | QR codes |
| `vuedraggable` | drag reorder |
| `vue3-toastify` | toasts |
| `@fontsource/hanken-grotesk`, `@fontsource/jetbrains-mono` | bundled offline fonts, 4 weights each |

The Quasar extras `roboto-font` and `material-icons` are also bundled (`quasar.config.ts:29-30`).

**Boot order** (`quasar.config.ts:14`):

1. `axios`: loads the whole kv-store into the renderer, turns on optional response-time logging, sets `baseURL = http://<pos:IpAdress>:8000` (default `127.0.0.1`), adds the bearer token, and handles 401 and the licence 503 (`src/boot/axios.ts:86-148`).
2. `theme`: fonts and the saved light/dark theme.
3. `virtual-keyboard`: reads the on/off flag from **localStorage**.
4. `toastify`: toasts close after 1 s, top-right.
5. `backend-listener`: dead code, see §6.

**Windows.** Two `BrowserWindow`s load the same SPA (`src-electron/electron-main.ts:48-152`):

- the **main kiosk window**: fullscreen, `kiosk: true`, on the primary display;
- the **client display window**: `#/client-display`, kiosk on the second monitor, or a framed 16:9 "preview" window when opened by hand.

Both windows run every boot file and the whole `MainLayout`. So the client display window also mounts the internet warning, the licence gate, the licence banner, the operator dialogs and `operator.init()` (`src/layouts/MainLayout.vue:1-46`, `src/router/routes.ts:48-53`).

**App-wide overlays** mounted in `MainLayout`:

- `InternetWarningDialog`: main PC only.
- `LicenseBlockedScreen`: full-screen licence kill switch.
- `LicenseWarnBanner`: prepaid "top up soon" banner, 38 px.
- `OperatorQrDialog`, `IncomingCallDialog`, `IncomingCallBanner`: operator mode.

### 0.1 Role model: four separate axes

The brief speaks of "device roles (cashier / operator / KDS / client display)". In the code these are four independent things, and the rewrite should keep them separate:

| Axis | Values | Where decided | Effect |
|---|---|---|---|
| **User role** (from the backend login) | `ADMIN`, `MANAGER`, `CASHIER`, `CHEF`, `WAITER` (`src/composables/usePermissions.ts:25`) | `POST /auth-login`, cached in kv `auth_user` | Role-based permission logic **on the client** (`usePermissions.ts:41-68`). ADMIN and `'*'` pass everything. MANAGER passes everything except `'*'`. CASHIER may only add `expenses.manage`/`expenses.view` to backend-granted permissions. **CHEF is forced to `/kds`** (`src/router/index.ts:49-51`, `src/pages/PinPage.vue:253`). WAITER and the courier role are mobile-app roles; the desktop only creates their accounts and login QR codes. |
| **PC role** | main PC (the backend runs on this machine) or secondary terminal | `pos:IpAdress` is loopback (`127.0.0.1`/`localhost`/`::1`) → main (`src/composables/useDeviceRole.ts:24-31`, `src-electron/device-role.ts:6-18`) | Main PC only: the internet-down dialog, the Telegram report archive and bot, the global-tweaks server (`:8770`) and the report relay (`:8771`). Secondary PCs show only the inline internet chip, and forward report refreshes and global tweak writes to the main PC. The licence screen is the same on both. |
| **Window kind** | cashier kiosk window, client display window | `electron-main.ts` | The client display is an order-status board ("being prepared / ready" numbers with a sound), **not** a mirror of the cart. |
| **Phone-link role** (operator mode) | `operator` or `cashier`, reported by each paired Android phone | `src-electron/operator-protocol.ts:93`, `src/utils/operatorCalls.ts:46` | Changes how the till handles that phone's calls: live call list, caller-ID popup, order links. |

There is **no "this PC is a KDS" setting**. A PC is a KDS only because a CHEF logs in on it. The till, KDS and settings are all reached by logging in on the same picker.

### 0.2 Route table (`src/router/routes.ts`; guard in `src/router/index.ts:43-73`)

| Route | Name | Page | Gate (`meta.permissions`) |
|---|---|---|---|
| `/` | `users` | `IndexPage.vue` (staff picker) | none |
| `/pin` | `pin` | `PinPage.vue` | none |
| `/orders` | `orders` | `OrdersPage.vue` (cashier home) | none |
| `/create-order` | `create-order` | `CreateOrderPage.vue` | none |
| `/kds` | `kds` | `KDSPage.vue` | none (CHEF is forced here) |
| `/update` | `update` | `UpdatePage.vue` | none (the page asks for a manager PIN or tech code itself) |
| `/expenses` | `expenses` | `ExpensesPage.vue` | `expenses.manage` |
| `/client-display` | `client-display` | `ClientDisplayPage.vue` | none; `meta.fullscreen` |
| `/settings` | (layout) | `SettingsLayout.vue`; `''` redirects to `settings-receipt` | `settings.view` |
| `/settings/receipt` | `settings-receipt` | `ReceiptSettings.vue` | `receipt.manage` |
| `/settings/printer` | `settings-printer` | `PrinterSettings.vue` | `printer.manage` |
| `/settings/display` | `settings-display` | `DisplaySettings.vue` | `display.manage` |
| `/settings/order-types` | `settings-order-types` | `OrderTypesSettings.vue` | `display.manage` |
| `/settings/discount` | `settings-discount` | `DiscountSettings.vue` | `display.manage` |
| `/settings/categories` | `settings-categories` | `CategoriesSettings.vue` | `categories.manage` |
| `/settings/users` | `settings-users` | `UsersSettings.vue` | `users.manage` |
| `/settings/products` | `settings-products` | `ProductsSettings.vue` | `products.manage` |
| `/settings/roles` | `settings-roles` | `RolesSettings.vue` | `'*'` (admin only) |
| `/settings/backup` | `settings-backup` | `BackupSettings.vue` | `display.manage` |
| `/settings/courier-qr` | `settings-courier-qr` | `CourierQrSettings.vue` | `users.manage` |
| `/settings/telegram-reports` | `settings-telegram-reports` | `TelegramReportsSettings.vue` | `telegram.manage` |

That is 8 top-level pages, the settings shell and 12 settings pages: 21 routed components in all. There is **no catch-all route**: `ErrorNotFound.vue` is never routed, so an unknown hash shows a blank page.

**Guard facts:**

- A route with no `meta.permissions` is allowed **even with nobody logged in** (`src/router/index.ts:58`, which comes before the `!user` check at `:60`). `/orders`, `/create-order` and `/kds` are protected only by the backend answering 401.
- The `meta.requiresAdmin` branch (`index.ts:56-66`) is dead: no route sets it.

## 1. Screens and flows by role

**How this section is organised:**

| Sections | Covers |
|---|---|
| 1.2 | Login, PIN and logout, used by everyone |
| 1.3–1.6 | The cashier's till |
| 1.7 | The kitchen |
| 1.8 | The customer screen |
| 1.9 | Operator mode |
| 1.10–1.12 | Gates that can appear over any screen |
| 1.13 | Settings, for managers and admins |

UI text is quoted verbatim in Uzbek with an English gloss in brackets. The app has no translation layer.

**Who reaches what.** These are the client-side rules from `src/composables/usePermissions.ts:41-68` and the guard in `src/router/index.ts:43-73`; the backend may enforce more.

- **CASHIER** lands on `/orders`.
  - Can use the orders board, create order, payment, order info, and logout with shift close.
  - Can use expenses, because `expenses.manage` is on the cashier allowlist.
  - Can open the KDS from the footer button "Oshxona" (Kitchen).
  - Can open the update page, but must enter a manager PIN or a tech code there.
  - Cannot open settings or cancel orders.
  - Cannot give discounts unless this PC's discount policy allows it with a PIN.
- **MANAGER** lands on `/orders`.
  - Can do everything a cashier can.
  - Can open every settings page except Roles (`'*'`).
  - Can cancel orders and give discounts without a PIN.
  - Like everyone, cannot pay an order that another user created (§6.1).
- **ADMIN** is not offered in the login picker; the code says admins use the backend panel (`usePermissions.ts:5-6`, `IndexPage.vue:146-149`). An admin session, if one exists, passes every check.
- **CHEF** lands on `/kds`. Every other route redirects back to `/kds`, so a chef also **cannot log out** (§6.1).
- **WAITER** and **courier** are not part of the desktop app. The desktop only creates their accounts and their login QR codes (§1.13).

### 1.1 App shell and app-wide overlays (`src/layouts/MainLayout.vue`)

Every route, including `/kds` and `/client-display`, renders inside `MainLayout`. So these overlays exist in **both** windows: the cashier kiosk and the customer display.

- Mounted once per window: `InternetWarningDialog` (`:14-18`, enabled only when `isMainPc`), `LicenseBlockedScreen` (`:28`), `LicenseWarnBanner` (`:35`), `OperatorQrDialog`, `IncomingCallDialog`, `IncomingCallBanner` (`:42-44`). `operator.init(router)` on mount (`:70`). `useNetworkStatus()` and `useLicenseStatus()` are instantiated here (`:62-64`), so their poll loops live for the whole window lifetime.
- When the license `warn` banner is visible (and the route is not `meta.fullscreen`), the page container gets `padding-top: 38px` (`:74-79`, `:89-90`).
- Overlay stacking order (z-index), useful to reproduce: LicenseBlockedScreen 6000 (`LicenseBlockedScreen.vue:249`) > LicenseWarnBanner 5500 (`LicenseWarnBanner.vue:49`) > NetworkDiagnostics 5000 (`NetworkDiagnostics.vue:538`) > InternetWarningDialog 4500 (`InternetWarningDialog.vue:148`) > IncomingCallDialog / OperatorQrDialog 4200 (`IncomingCallDialog.vue:88`, `OperatorQrDialog.vue:39`) > IncomingCallBanner 4100 (`IncomingCallBanner.vue:54`).

### 1.2 Login, PIN, logout and shift close (all roles)

#### User picker / login screen (`src/pages/IndexPage.vue`, route `/`, name `users`)
- **Mount = logged-out state.** On mount it deletes `auth_token` and `auth_user` from the kv-store (broadcast to every window, so the client display drops to standby), then loads staff and the logo (`IndexPage.vue:371-381`).
- **Top-left buttons**: refresh icon = full `window.location.reload()` (spinner while reloading, re-runs axios boot so a changed IP is re-resolved) (`:386-395`, `:251-255`); gear icon = device settings modal (`:397-399`, `:284-299`). Neither button is permission-gated (see Defects).
- **Centre**: logo = `display.logoBase64` from Electron display settings, else bundled `src/assets/logo.png` (`:128-142`, `:403-405`); title "Foydalanuvchini tanlang" (Choose a user) (`:407`).
- **Staff grid** from `GET /cashiers` (public, no auth; returns CASHIER + MANAGER + CHEF): responsive auto-fill grid of cards with initials avatar, green dot when `on_shift`, full name, and the subtitle "Smenada" (On shift) or the raw role code (e.g. `CASHIER`, untranslated) (`:224-246`, `:414-430`).
- **States**: "Yuklanmoqda…" (Loading) only while the list is empty (`:409`); empty state "Foydalanuvchilar topilmadi" (No users found) + hint "Kassir hisoblari hali yaratilmagan. Hisoblarni serverdagi Alpha POS boshqaruv ilovasidan qo'shing." (accounts not created yet; add them in the server admin app) (`:436-443`). Any fetch error (including 5xx) also lands here, because the catch just empties the list (`:240-242`).
- **Tap a card** → stores `{userId, email, name}` in the Pinia `pinHandoff` store (`src/stores/pin-handoff.ts`) and pushes `/pin` (`:257-260`). Nothing goes into the URL.
- **Device settings modal "Sozlamalar"** (Settings) (`:448-537`), closes on backdrop tap:
  - Left column "Server IP manzil" (Server IP address): text input (placeholder `0.0.0.0`, autofocused 50 ms after opening, `:267-271`) + `NumericKeyboard` with a dot key (`:454-474`, handlers `:338-348`).
  - Right column "Qurilma sozlamalari" (Device settings): toggle "Mijozlar displeyi" (Customer display) with hint "Ikkinchi monitor ulansa avtomatik ochiladi" / "Ochilmaydi va ochiq oyna yopiladi" (auto-opens on a second monitor / will not open and closes the open window). It saves immediately through `window.electron.settings.getDisplay()` + `saveDisplay({...current, clientDisplayEnabled})`, rolls back on failure, and is disabled while busy (`:484-505`, `:304-330`). Toggle "Virtual klaviatura" (On-screen keyboard), hint "Ekranda klaviatura ko'rsatiladi" / "Faqat fizik klaviatura ishlatiladi" (`:508-523`), persisted in `localStorage` (`src/boot/virtual-keyboard.ts:4-17`).
  - Buttons "Bekor qilish" (Cancel) and "Saqlash" (Save). Save requires a non-empty IP; it writes `pos:IpAdress`, sets `api.defaults.baseURL = http://<ip>:8000` and reloads the window (`:527-535`, `:350-365`). The IP is not validated.
- **Network diagnostics takeover** (`NetworkDiagnostics`, see §1.10) shows when `useNetworkStatus().failureReason` is `no-network` or `server-unreachable` and the user has not dismissed it. It can only be dismissed when the staff list is non-empty (`:77-88`, `:544-553`). It emits `save-ip` (same save + reload path, `:50-61`) and `open-wifi` (`window.electron.system.openWifi()`, `:38-44`). The support phone it shows comes from kv `pos:supportPhone`, default `+998 90 000 00 00` (`:31-34`).
- **Silent localhost recovery**: on the first connectivity failure per page load, if the configured IP is not `127.0.0.1`, it probes `127.0.0.1:8000` via `window.electron.system.probeTcp(...,1500)`. If that answers, it saves `127.0.0.1` as the server and reloads, without asking (`:92-122`).
- **Reload overlay** "Yangilanmoqda…" (Refreshing) covers everything while reloading (`:556-559`).

#### PIN screen (`src/pages/PinPage.vue`, route `/pin`)
- Fixed top-left back arrow → `/users` (`:10-12`, `:277-279`); user's name (falls back to "User") (`:15`, `:150-154`); 4 PIN dots, replaced by a spinner while verifying (`:18-28`); error line (`:33-35`).
- Keypad 1–9, "⌫", 0, "Bekor qilish" (Cancel = back) (`:38-61`). Keys are disabled while verifying.
- Physical keyboard: digits, Backspace, Escape = back (`:178-201`). A 500 ms interval keeps refocusing the wrapper so typed digits are captured (`:204-212`, `:285-305`).
- Guard: if neither a user id nor an email was handed off, it goes straight back to `/users` (`:287-292`, `:215-218`). The `route.query.email/user_id/name` fallbacks (`:136-154`) are never used; nothing navigates to `pin` with a query.
- **Submit** fires automatically on the 4th digit (`:160-169`): `POST /auth-login {user_id | email, password: +pin}` (PIN sent as a number) (`:225-230`).
  - Success: awaits `write('auth_token')` and `write('auth_user', user)` (`:237-238`); fire-and-forget `loadPaymentMethods()`, `loadInstantProducts()` and `ensureShiftStarted()` (`:242-250`); `router.replace` to `/kds` for CHEF, else `/orders` (`:253`).
  - Any HTTP error status → "PIN noto'g'ri" (Wrong PIN), PIN cleared (`:260-265`). No response → "Server bilan aloqa yo'q. Lokal serverni tekshiring." (No connection to the server. Check the local server.) (`:269`). There is no offline/cached login.
- **Shift start** is implicit: `ensureShiftStarted` (`src/composables/useShift.ts:14-25`) calls `GET /shifts/current` and, if no open shift, `POST /shifts/start`. Errors are swallowed and nothing is shown. It runs for every role, including MANAGER and CHEF.

#### Logout and shift close (`src/components/LogOutButton.vue`, `src/components/ShiftCloseDialog.vue`)
- Footer button "Chiqish" (Log out) (`LogOutButton.vue:3-7`) opens a teleported confirm (blurred backdrop, backdrop tap closes): "Chiqishni tasdiqlaysizmi?" (Confirm logout?) / "Tizimdan chiqilgandan so'ng qayta kirish talab qilinadi." (You will have to log in again) (`:11-32`).
  - "Smenani yakunlash va chiqish" (End shift and log out) → ShiftCloseDialog (`:18-21`, `:58-61`).
  - "Bekor qilish" (Cancel).
  - "Chiqish (smena ochiq)" (Log out, shift stays open) → `POST /auth-logout` (errors ignored), then delete `auth_token`/`auth_user` and replace to `/users` (`:23-28`, `:64-82`).
- **ShiftCloseDialog** "Smenani yakunlash" (End shift): full-screen teleported panel (`ShiftCloseDialog.vue:4-68`).
  - Summary shows only "Buyurtmalar" (Orders) = `total_orders` from `GET /shifts/current`; revenue and expected amounts are deliberately hidden (blind count) (`:16-23`, `:99-114`).
  - Left: one button per active payment method (merged "Karta", so the codes are CASH/HUMO/PAYME by default) showing the counted amount, hint "Har bir tur bo'yicha sanalgan pulni kiriting" (Enter the counted money per type) (`:27-40`, `:81-84`).
  - Right: a big display for the selected type + numpad 1–9 / "C" / 0 / "⌫", max 12 digits (`:43-54`, `:116-126`).
  - Footer "Bekor" (Cancel) and "Smenani yakunlash" (End shift; "Yakunlanmoqda…", Closing, while busy) (`:58-64`).
  - Confirm (`:142-170`): with no open shift id → toast "Ochiq smena topilmadi" (No open shift found) and log out. Otherwise `POST /shifts/end {counted:{CODE:int}, notes:''}`. Success → toast "Smena yakunlandi" (Shift ended) and log out. Refusal → toast with the localised reason (unpaid/open orders → "Smenani yopib bo'lmaydi: to'lanmagan (ochiq) buyurtmalar bor. Avval to'lang yoki bekor qiling.", Cannot close: unpaid orders exist; pay or cancel them first; "Smena faol emas.", Shift not active) and the dialog stays open (`:132-140`).
  - There is no read-only summary after closing (MONEY_SHIFT_SPEC §1.5 asks for one) and no notes input (`notes` is always `''`).

### 1.3 Cashier till: orders board, order entry, payment

#### Orders board (`src/pages/OrdersPage.vue`, route `/orders`): the cashier's home screen
- **Header**: title "Buyurtmalar" (Orders); filter chips "To'lanmagan" (Unpaid; the default), "Jarayonda" (In progress = `PREPARING`), "Hammasi" (All), "Bekor qilingan" (Cancelled); a "To'langan" (Paid) chip is commented out (`:6-19`, `:324-330`, default `:340`). Right: "+ Buyurtma yaratish" (+ Create order) → `/create-order` (`:22-24`, `:500-502`).
- **List**: a sticky column header, always shown: "#", "Tur" (Type), "Mahsulot" (Items), "Izoh" (Note), "Telefon" (Phone), "Summa" (Amount), "Vaqt" (Time), "Holat" (Status) (`:39-48`). Six skeleton rows on first load only (`:52-63`). Empty state "Buyurtmalar topilmadi" (No orders found) (`:31-34`).
- **Row**: `#display_id`; order-type chip (tap = inline type popover, see below; disabled when CANCELLED); "N ta mahsulot" (N items); description; phone formatted `+998 XX XXX XX XX` when longer than 4 chars; total + "so'm" (green when `is_paid`); `HH:MM` from `created_at`; status label OPEN "Ochiq", PREPARING "Jarayonda", READY "Tayyor", PAID "To'langan", CANCELLED "Bekor qilingan", anything else shown raw (`:65-104`, `:332-338`, `:372-382`, `:414-434`). Maximum 100 rows: `per_page: 100`, no pagination (`:468-470`).
- **Inline type change**: tapping the "Tur" chip opens a popover teleported to `<body>` and positioned under the chip, listing HALL/DELIVERY/PICKUP labels. Choosing one sends `PATCH /orders/{id}/type` and does a quiet refetch; a failure is only logged to the console (`:107-128`, `:389-412`).
- **Row tap** → `GET /orders/{id}` (accepts `data.order` or `data`), maps items, creator (`user` ?? `cashier`) and courier (`courier_assignment` preferred over legacy `delivery_person`) (`:346-361`, `:445-455`, `:482-493`). **Which dialog opens depends on the active filter, not on the order**: filter "To'lanmagan" opens PaymentConfirmationDialog (`navigate-on-close=false`), any other filter opens OrderInfoDialog (`:356-360`, `:131-166`). No spinner is shown during the detail fetch, and a failure does nothing.
- **Footer**: left `AdminSettingsButton` (label "Sozlamalar", only when `hasPermission('settings.view')`), `LogOutButton` "Chiqish" (Log out), `ThemeToggleButton`; centre `AppClock` + `InternetStatusIcon` (§1.10); right a pulsing "Yangilanish mavjud" (Update available) pill when `useAppUpdate().hasUpdate` → `/update` (§1.12), `OperatorModeButton` (§1.9), "Xarajatlar" (Expenses, only when `hasPermission('expenses.manage')`, which includes CASHIER) → `/expenses`, and "Oshxona" (Kitchen) → `/kds` (`:169-213`, `:243-246`). The logged-in user's name is not shown anywhere on this screen.
- **Live refresh**: a 3 s poll that skips while the payment or info dialog is open (`:539-560`); every SSE event from `useOrderStream` also triggers a quiet refetch (`:566-571`); the Telegram receipt print-job loop runs only while this page is mounted (`:545`, `:573-582`). After pay, cancel or a type/courier change, the list refetches (`:504-528`).

#### Create order (`src/pages/CreateOrderPage.vue`, route `/create-order`)
- **Layout**: 2-column grid, a fixed 360 px receipt column plus the product area (`CSS :831-844`), with a bottom panel for the keyboard and the action row (`:174-211`). The internet-down modal is suppressed for the page's lifetime (`:262`).
- **Receipt column "Chek"** (Receipt) (`:9-56`): empty "Mahsulotlar yo'q" (No items). Each line shows name, unit price "so'm", "−" / qty / "+" (minus at qty 1 removes the line) (`:662-677`). Tapping a line opens the per-line note dialog; the note is shown under the line (`:17`, `:37-39`, `:682-696`). Lines are keyed by `productId`: adding the same product again increments the quantity, so one product cannot appear twice with different notes (`:628-650`). Flash animations play on add/qty/total (`:425-450`). Total "Jami" (`:45-55`, `:452-456`).
- **Header row**: order-type buttons for HALL/PICKUP/DELIVERY with labels from `useOrderTypes` (defaults "Zal", "Olib ketish", "Yetkazib berish"), default HALL (`:65-74`, `:363-367`, `:378`); search input "Mahsulot qidirish" (Search product; focusing it opens the keyboard) with a clear "×" (`:75-91`); the `OrderDetailsDialog` trigger icon (`:93-99`).
- **Category chips**: "Barchasi" (All) plus `GET /categories?status=ACTIVE&per_page=100`; chip background = `category.colors[0]`; single-row scroll or multi-row wrap per `useCategoryLayout` (Settings → Display); picking a category hides the keyboard (`:102-125`, `:359`, `:463-482`).
- **Product grid**: text tiles (name + price "so'm"), bottom border coloured by `product.colors[0]`, fixed 3 per row (`width: 32%`), no images (`:128-152`, `CSS :1268-1283`). Each view (all / one category / search) is one `GET /products` call (`per_page=100`, `search` or `category_ids`), memoised per visit, with a sequence guard against stale answers (`:542-600`). Search is debounced 220 ms and clears the category (`:602-622`). "Ko'proq ko'rsatish" (Show more) appends the next page when `pagination.has_next` (`:154-165`). States: "Yuklanmoqda…" or "Mahsulot topilmadi" (No product found); the latter is also what a failed fetch shows (`:129-132`, `:590-596`).
- **Adding a product** increments or adds the line, then clears the search, resets to "Barchasi" and reopens the keyboard (`:625-660`).
- **Bottom panel**: only when the virtual keyboard is enabled and open, a built-in hard-coded Latin QWERTY + "⌫" (no digits, no Cyrillic) and "Bo'sh joy" (Space) (`:175-200`, `:339-354`). Always visible: "Orqaga" (Back) → `/orders`, discarding the cart without confirmation (`:190-192`, `:806-808`), and "Saqlash" (Save; disabled when empty or while submitting; shows "Yuklanmoqda...") (`:201-209`).
- **Caller phone**: prefilled only from `?phone=`, which is set by the incoming-call dialog's "+ Yangi buyurtma" button (§1.9). It is never taken from a live call automatically, and a query change while on the page is watched (`:399-418`, `:810-815`).
- **Save flow** `createOrderAndOpenPayment` (`:699-778`):
  1. Payload `{order_type, items:[{product_id, quantity, detail}]}`. `detail` is the per-line note; it is not in the TS interface (`:316-329` vs `:706-710`).
  2. The phone is attached only if `normalizeUzPhone` yields `998XXXXXXXXX`. A trimmed address goes to `delivery_address`, the note to `order_note`, and both are also composed into the legacy `description` as "address — note". `customer: {name?, phone}` is sent only together with a valid phone (`:713-739`).
  3. `POST /orders/create` → `data.order_id`, `data.display_id` (`:744-748`).
  4. If there is a phone, `operator.notifyOrderCreated(phone, orderId, name)` tells the paired operator phones (`:750-752`).
  5. `window.electron.reports.capture(orderId, 'created')` queues a Telegram-report refresh; errors are logged only (`:755-760`).
  6. If the print policy says "before" for this order type and the order is not all-instant products → `printReceipt` → `window.electron.printer.printReceipt({...})` (`:762-768`, `:485-529`). A print failure is logged to the console only.
  7. The payment dialog opens (`:771`). On create failure: native `alert('Buyurtma yaratishda xatolik yuz berdi')` (Error creating order) (`:772-774`).
- **After the payment dialog**: paid, or closed with "Keyinroq" (Later) → the form resets and the dialog navigates to `/orders` (default `navigateOnClose=true`) (`:781-804`; `PaymentConfirmationDialog.vue:955-957`, `:980-984`). The order stays unpaid on the board.

#### Customer and delivery panel (`src/components/OrderDetailsDialog.vue`, opened from Create order)
- **Trigger**: a 48 px icon button (`person_pin_circle`) with a dot once any data is entered (`:4-7`, `:225-227`).
- **Full-screen panel** "Mijoz va yetkazib berish" (Customer and delivery), teleported (`:10-180`). The "×" close button calls `save()`, so with an incomplete phone number it refuses to close and refocuses the phone field (`:20-22`, `:430-434`).
- **Fields** (all `<button>`s, not inputs): "Telefon" with a fixed "+998" prefix and the 9 digits formatted `XX-XXX-XX-XX`, plus a spinner while looking up; "Manzil" (Address); "Izoh" (Note) (`:30-63`, `:242-250`).
- **Quick fill** from the operator phone's live and recent calls: chips labelled "Qo'ng'iroqdagi raqamni kiritish" (Insert the number from the call) with state icons and tooltips "Suhbatda" (In call), "Qo'ng'iroq qilmoqda" (Ringing), "Kutmoqda" (On hold), "Yaqinda qo'ng'iroq qilgan" (Called recently) (`:65-85`, `:331-355`). The data comes from `operator.quickFillCalls` (§1.9).
- **Validation**: "Telefon raqamini 9 ta raqam bilan to'liq kiriting" (Enter all 9 digits) (`:87-89`, `:253-258`).
- **Client lookup**: 200 ms after the 9th digit (also on open, and on quick fill) → `GET /clients/lookup?phone=998XXXXXXXXX` with a version guard (`:277-316`). A returning client shows a card with the name (or "Ism yo'q", No name), "N ta buyurtma · oxirgi: dd.mm.yy" (N orders · last: date), and the tag "Doimiy" (Regular) (`:95-102`, `:268-275`). "Mijoz ismi (saqlanadi)" (Customer name, will be saved) is offered when the client is new or nameless (`:106-118`). The new-number hint reads "Yangi raqam. Ism kiritsangiz, keyingi safar avtomatik chiqadi." (New number. Enter a name and it will appear automatically next time.) (`:119-121`). "Oldingi manzillar" (Previous addresses) shows up to 5 distinct past delivery addresses as chips that fill the address (`:124-137`, `src/utils/customerHistory.ts:41-56`).
- **Note templates**: one hard-coded chip, "O'zi olib ketish" (Self pickup), which appends to the note (`:142-152`, `:369-375`).
- **Keyboards**: `NumericKeyboard` for the phone, `VirtualKeyboard` (with a digit row) for name/address/note (`:156-170`). Both render nothing when the virtual keyboard is disabled.
- **Footer**: "Tozalash" (Clear) and "Saqlash" (Save; disabled when the phone is partial). Save emits address, note, phone (canonical) and name to the page (`:173-176`, `:386-440`).
- While the panel is visible it tells the operator store that an order is being entered, so the incoming-call modal stays out of the way (`:357-362`).

#### Line note dialog (`src/components/ReceiptItemDescriptionDialog.vue`)
- Modal "Mahsulot tavsifi" (Item description) with a real `<textarea placeholder="Tavsif">` (also typeable from a physical keyboard) and an inline `VirtualKeyboard` with a digit row (`:4-10`).
- There are no buttons: the Cancel/Save buttons are commented out (`:13-16`). Tapping the backdrop saves and closes (`:2`, `:60-63`), so there is no way to cancel an edit.

#### Payment screen (`src/components/PaymentConfirmationDialog.vue`, used by Orders and Create order)
- **Shell**: full-screen fixed overlay (z 4000) with a blurred backdrop and a fade transition (`:7-9`, `CSS :1013-1037`, `:1833-1840`). The internet-down modal is suppressed while it is open (`:577`).
- **Header**: "#display_id"; an order-type pill that opens a popover with HALL/DELIVERY/PICKUP (`PATCH /orders/{id}/type`; on failure native `alert("Buyurtma turini o'zgartirib bo'lmadi")`, Could not change the order type; switching to DELIVERY loads couriers) (`:12-35`, `:496-523`). For DELIVERY only, a courier pill "Kuryer" (Courier) opens a picker with "Tanlanmagan" (None) plus active couriers with phones, or "Kuryerlar yo'q" (No couriers). The change is optimistic and reverts on failure (`:37-73`, `:525-567`). Close "×" = "later" (`:75-77`).
- **Left column, summary**: item rows "name ×qty price" (`:83-89`). The discount block is gated by `discountMode` (`:92-178`, `:598-610`):
  - `blocked` (cashier, policy disallows): lock text "Promokod uchun menejer ruxsati kerak" (Manager permission needed for a promo code).
  - `pin` (cashier, policy allows): button "Promokod berish (PIN)" (Give a promo code (PIN)) opens a 4-digit PIN pad "Promokod uchun PIN" (PIN for promo code), with "PIN noto'g'ri" on mismatch and "×" to close. The PIN is compared locally against `pos:discountPolicy.pin` (`:342-378`, `:612-639`). It unlocks only for this dialog opening (`:834`).
  - `open` (MANAGER/ADMIN, or unlocked): field "Promokod (%)" (read-only input that opens a numpad sheet; 0–100) with a clear "×" and a quick "10%" button (`:110-138`, `:640-686`), and field "Promokod" (code; read-only input that opens the text keyboard sheet; placeholder `PROMO2026`) with "Qo'llash" (Apply) → `POST /orders/{id}/apply-discount {code}`, then `GET /orders/{id}` to re-read `total_amount`. It shows "✓ CODE" when applied, the server message or "Promokod qo'llab bo'lmadi" (Could not apply the code), or "Server bilan aloqa yo'q" (No connection to the server). "×" removes it via `POST /orders/{id}/remove-discount` (`:140-176`, `:751-797`). Both the manual percentage and the promo code are labelled "Promokod".
  - Totals: the original total struck through with "−N%", and the effective total = `round(baseTotal × (1 − pct/100))`, where `baseTotal` is the post-promo total (`:180-186`, `:683-690`).
- **Right column, calculator** (`:190-286`):
  - Display of the typed amount "so'm".
  - Payment-lines list (empty hint "Summani kiriting va to'lov turini tanlang", Enter the amount and choose a payment type) with a coloured method label, amount and remove "×".
  - Status: "Qoldi" (Remaining) / "Qaytim" (Change) / "✓ To'liq to'landi" (Fully paid), computed from total − paid lines − typed amount (`:212-228`, `:692-698`); validation text below it (`:229-231`).
  - Payment-method buttons from `usePaymentMethods` (icon via `v-html`, label, colour; grid or vertical layout per prefs) (`:233-249`).
  - Numpad 1–9, "C", 0, "⌫", max 9 digits (`:250-263`, `:729-739`).
  - Quick amounts "+1k +5k +10k +50k +100k" (configurable), "MAX" (= remaining), and "Tozalash" (Clear, resets all lines) (`:266-285`, `:740-745`, `:817-821`).
  - Tapping a method adds a line with the typed amount, or with the remaining amount if nothing was typed. Cash may exceed the total (change); non-cash may not (`:801-812`).
- **Payment methods**: backend `/payment-methods` cached at login, falling back to Naqd/Uzcard/Humo/Payme. UZCARD + HUMO are always merged into one "Karta" (Card) button that records as `HUMO` (`src/composables/usePaymentMethods.ts:32-67`).
- **Validation** (`src/utils/paymentCheckout.ts:121-167`): every line must be a whole positive so'm ≤ 999,999,999; the sum must be ≥ total ("To'lov summasi chekdan kam.", Payment is less than the check); non-cash ≤ total ("Qaytim faqat naqd pul bilan berilishi mumkin.", Change can only be given in cash); a zero total must have no lines; `payment_method` = dominant tender.
- **Footer** (`:292-340`):
  - Left: MANAGER/ADMIN get "Bekor qilish" (Cancel order) → native `confirm('#N buyurtmasini bekor qilishni tasdiqlaysizmi?')` → `POST /orders/{id}/cancel` → `reports.capture('cancelled')`; on failure `alert('Buyurtmani bekor qilishda xatolik')` (`:986-1009`). Cashiers get "Chek chiqarish" (Print check) there instead; managers have it in the centre (`:303-317`, `:864-883`).
  - Right: a cross-cashier note "Buyurtmani boshqa kassir (Name) yaratgan — faqat o'sha to'lay oladi" (Another cashier (Name) created this order; only they can pay it), "Keyinroq" (Later) and "To'landi" (Paid; disabled until valid, while loading, or for a cross-cashier order) (`:319-339`, `:850-860`).
- **Pay** `onConfirmPayment` (`:918-978`):
  1. Get or create an idempotency attempt `pos:pending-payment:<orderId>` = `{fingerprint, key}`, awaited on disk first (`paymentCheckout.ts:194-215`).
  2. `POST /orders/{id}/pay {payments:[{method,amount}], discount_percent, payment_method}` with header `Idempotency-Key: smart-pos-pay:<orderId>:<uuid>`.
  3. On success: clear the attempt, auto-print per the "after" policy (skipped for all-instant orders; the payload includes `subtotal` and `discountPercent`) (`:888-916`), `reports.capture('paid')`, emit `paid`, close.
  4. On failure: the attempt is kept for network errors, 409 or 5xx, otherwise cleared (`paymentCheckout.ts:225-227`). The inline message is "To'lov amalga oshmadi. Ma'lumotlarni tekshirib, qayta urinib ko'ring." (Payment failed; check and retry), plus a native `alert("To'lov amalga oshmadi")`. If a kept attempt exists with different tenders: "Avvalgi to'lov urinishining javobi aniqlanmagan. Uni o'zgartirmasdan qayta yuboring." (The previous attempt's outcome is unknown; resend it unchanged.)
- **Reset on every open**: lines, inputs, promo, unlock, PIN, type and courier are re-synced from props (`:825-846`).
- **Discount sheet**: a bottom sheet with title "Promokod (%) N%" or "Promokod kodi …" and "✓ Tayyor" (Done). It holds `VirtualNumpad` (always visible) for the percentage, or `VirtualKeyboard` (hidden when the on-screen keyboard is off) for the code (`:380-412`).
- **Physical keyboard**: none. Amounts, percentage and code can only be entered on screen.

#### Order info dialog (`src/components/OrderInfoDialog.vue`, opened from Orders when the filter is not "Unpaid")
- Centred card (max 560 px, z 2000), backdrop tap closes (`:2-4`, `CSS :395-419`).
- Header: "#display_id", a coloured order-type pill (tap = type popover; `PATCH /orders/{id}/type`, failure logged to the console only) (`:9-33`, `:296-312`); close "×" (`:35-46`); "Izoh" (Note) block when there is a description (`:49-65`); for DELIVERY a "Kuryer" row with a picker ("Tanlanmagan", couriers + phone, "Kuryerlar yo'q") (`:67-110`, `:314-368`).
- Items: index, name, "×qty", optional per-item description (`:113-128`); "Mahsulotlar yo'q" (No items) when empty (`:130-142`); "Jami summa" (Total) (`:145-150`). OrdersPage never passes item descriptions, so that line never shows (Defects).
- Footer: "Yopish" (Close) and "Chek chop etish" (Print check; "Chop etilmoqda...", Printing, while busy; disabled with no items) → `printer.printReceipt` (`:153-172`, `:234-260`). There is no pay action here, even for an unpaid order.

### 1.4 Expenses from the cash drawer (`src/pages/ExpensesPage.vue`, route `/expenses`, `expenses.manage`)

- **Header**: back arrow (`router.back()`); "Xarajatlar (kassadan)" (Expenses, from the drawer); a "Smena xarajati" (Shift spending) total; "Yangi xarajat" (New expense; disabled with no shift) (`:4-18`, `:260-262`).
- **Init**: `getCurrentShift()`. With no shift id → banner "Ochiq smena yo'q — avval smenani boshlang." (No open shift; start a shift first). There is no button anywhere to start a shift; it only starts at login (`:270-283`). Then `GET /api/cashbox/shifts/{id}/expenses/` (`:290-294`). 401/403 → banner "Ruxsat yo'q (faqat xodim)." (No permission, staff only); 404 → "Xarajatlar serverda mavjud emas." (Expenses not available on the server); other errors are logged to the console only (`:284-289`).
- **List** rows: category chip (or "Kategoriyasiz", Uncategorised), comment (or "Izohsiz", No comment), recipient with a person or truck icon (or "Qabul qiluvchi ko'rsatilmagan", No recipient), date `dd.mm hh:mm`, "−amount so'm" (`:26-41`). "Yuklanmoqda…" / "Xarajatlar yo'q" (No expenses). Only the current shift is listed, and there is no edit or delete.
- **Add form** "Yangi xarajat (naqd)" (New expense (cash)), full screen (`:45-224`):
  - Field "Summa (so'm)" (Amount) → `VirtualNumpad`, max 12 digits (`:54-57`, `:479-484`).
  - Field "Xarajat kategoriyasi" (Expense category; required). It opens a list from `GET /api/cashbox/categories/` sorted by `sort_order`, with errors shown: "Faol xarajat kategoriyalari topilmadi." (No active categories), the 401/403 text "Kategoriyalarni ko'rish uchun server ruxsat bermadi." (The server denied access to categories), the HTTP code, or a network failure. Inline "Yangi kategoriya" (New category) uses a real `<input maxlength=100 placeholder="Kategoriya nomi">` + "Qo'shish" (Add) → `POST /api/cashbox/categories/ {name, sort_order}`; 401/403 → "Kategoriya qo'shish uchun menejer yoki admin ruxsati kerak." (Manager or admin permission needed) (`:59-130`, `:320-407`).
  - Field "Kimga (qabul qiluvchi)" (To whom, recipient; required). The search is seeded when opened and debounced 250 ms while typing: `GET /api/cashbox/recipients/search/?q=`. Results are grouped "Xodimlar" (Staff, with a role label) and "Yetkazib beruvchilar" (Suppliers, with balance); also "Tanlovni tozalash" (Clear selection), "Topilmadi" (Not found) and "Ism yozing…" (Type a name) (`:132-184`, `:409-477`).
  - Field "Izoh" (Comment) (`:186-189`).
  - Requirement chips Summa / Kategoriya / Qabul qiluvchi (`:191-195`).
  - Keyboard area: numpad for the amount, otherwise `VirtualKeyboard` (none while the category list is open unless creating one) (`:200-214`); keyboard Enter returns to the amount field (`:497-503`).
  - Footer "Bekor" (Cancel) and "Saqlash" (Save) → `POST /api/cashbox/shifts/{id}/expenses/ {amount, comment, category_id, recipient_user_id | recipient_supplier_id}`. Success: toast "Xarajat qo'shildi" (Expense added) and reload the list; 401/403 → banner; otherwise `data.message` / `data.errors.amount` / "Xatolik (HTTP n)" (`:216-221`, `:521-554`).

### 1.5 Footer widgets and on-screen keyboards

#### Footer and helper widgets
- `src/components/AdminSettingsButton.vue`: gear + "Sozlamalar" shown when `hasPermission('settings.view')`; pushes `settings-receipt` (`:1-12`, `:32-36`).
- `src/components/ThemeToggleButton.vue`: light/dark toggle with tooltip "Yorug' rejim" / "Qorong'i rejim" (Light / Dark mode), persisted in kv `pos:appTheme` (`:1-19`; `src/composables/useTheme.ts:12-36`).
- `src/components/AppClock.vue`: HH:MM with a flip transition (optional seconds), aligned to the whole second (`:1-63`).

#### On-screen keyboards (shared)
- `src/components/virtual-keyboard/VirtualKeyboard.vue`: layouts EN / UZ-Latin / UZ-Cyrillic / RU (`layouts.ts:9`, `:125-133`) plus a symbols page ("123"/"ABC"); shift (double tap = caps lock); first letter auto-capitalised unless in email mode; language key cycles layouts and persists kv `pos:vkLayout` (`:238-242`, `:352-359`); an optional digit row; keys for @ . , enter and hide; a 120 ms press flash. It renders nothing when the global toggle is off (`:4`), and it has no physical-keyboard handling.
- `src/components/virtual-keyboard/VirtualNumpad.vue`: 1–9 / C / 0 / ⌫. Always rendered, whatever the toggle says.
- `src/components/numeric-keyboard/NumericKeyboard.vue`: 1–9, "." or "C", 0, ⌫. Renders nothing when the toggle is off (`:2`).
- Global toggle: `src/boot/virtual-keyboard.ts` reactive `virtualKeyboardEnabled` (default ON) stored in `localStorage['pos:virtualKeyboardEnabled']` (`:3-15`). It is changed only from the login-screen settings modal (`IndexPage.vue:186-189`, `:521`) and read by SettingsLayout too (§1.13).
- Separate one-off keypads that are not shared: PIN keypad (PinPage), payment calculator pad, discount PIN pad, shift-close pad, Create-order QWERTY.
- **Physical keyboard support** exists only on the PIN screen, the IP input, the Create-order search input, the line-note textarea and the new-expense-category input.

### 1.6 Cross-screen states (cashier view)

| Condition | What the cashier sees | Evidence |
|---|---|---|
| Backend unreachable | Login: empty picker + NetworkDiagnostics takeover (+ silent localhost auto-switch); PIN: "Server bilan aloqa yo'q…"; Orders: stale list, or "Buyurtmalar topilmadi" on first load; Create: "Mahsulot topilmadi"; save → `alert` | `IndexPage.vue:77-122,240-242`; `PinPage.vue:269`; `OrdersPage.vue:474-477`; `CreateOrderPage.vue:590-596,772-774` |
| No internet (backend fine) | Internet-down modal is suppressed on Create order and while the payment dialog is open (the modal is described in §1.10) | `CreateOrderPage.vue:262`; `PaymentConfirmationDialog.vue:577` |
| License blocked | `LicenseBlockedScreen` overlay from MainLayout; any 503 `license_*` flips it immediately (§1.11) | `src/boot/axios.ts:131-140` |
| Shift not open | Nothing on Orders/Create order. Expenses shows a banner and disables "Yangi xarajat"; shift close says "Ochiq smena topilmadi" and logs out. There is no "start shift" button | `ExpensesPage.vue:274`; `ShiftCloseDialog.vue:147-153` |
| Not logged in | `/orders` and `/create-order` still render (no route meta); the first API 401 deletes the token and redirects to `/users` | `src/router/routes.ts:20-29`; `src/boot/axios.ts:122-130` |
| Role gating | Settings button: `settings.view` (MANAGER/ADMIN). Expenses: `expenses.manage` (CASHIER allowed). Cancel order: MANAGER/ADMIN. Discount: MANAGER/ADMIN, or cashier + local PIN when the policy allows. Pay: only the order's creator (applies to managers too) | `AdminSettingsButton.vue:32`; `OrdersPage.vue:246`; `PaymentConfirmationDialog.vue:600-610,853-856`; `usePermissions.ts:21,41-52` |
| Virtual keyboard OFF | Customer/delivery panel, promo code, and expense comment/recipient search cannot be typed at all (fields are buttons/read-only and the keyboards vanish) | `NumericKeyboard.vue:2`; `VirtualKeyboard.vue:4`; `OrderDetailsDialog.vue:31-62`; `PaymentConfirmationDialog.vue:143-151`; `ExpensesPage.vue:186-189` |

### 1.7 Kitchen display (`src/pages/KDSPage.vue`, `src/components/OrderCard.vue`, `src/composables/useKdsOrders.ts`)

- **Who/how reached:** route `/kds` (`src/router/routes.ts:30-34`), no permission meta. CHEF users land here after PIN (`PinPage.vue:253`) and the guard bounces CHEF from every other route back to `kds` (`router/index.ts:49-51`). Others reach it from the OrdersPage footer button "Oshxona" (Kitchen) (`OrdersPage.vue:208-211`).
- **Internet warning suppressed** for the whole page (`KDSPage.vue:136`), so a kitchen never gets the internet modal.
- **Board layout:** tickets distributed round-robin into N columns (ticket i -> column i % N) so reading order is row-major (`KDSPage.vue:10-23`, `:224-229`). N = chef-pinned 3/4/5/6 or "Avto" (Auto). Auto widths: <=500px 1, <=800 2, <=1100 3, <=1400 4, <=1600 5, else 6 (`:211-219`); at <=800px the pinned value is capped to the responsive value (`:220-222`). Board scrolls vertically; no virtualization (`:560-575`).
- **Ordering:** oldest first by `created_at` (`useKdsOrders.ts:112`). The template comment still says "newest->oldest" (`KDSPage.vue:7-9`, stale).
- **States:** loading text "Buyurtmalar yuklanmoqda…" (Loading orders…) only before first load (`:26-28`); empty "Buyurtmalar yo'q" (No orders) on the in-progress tab or "Tayyor buyurtmalar yo'q" (No ready orders) on the ready tab (`:29-33`); error banner at top with the message and "Qayta urinish" (Retry) button, disabled while loading (`:3-6`). On a failed refresh the last good board stays on screen (`useKdsOrders.ts:116-118` only sets `loadError`). There is no offline/diagnostics overlay on this page (NetworkDiagnostics is only on the user picker).
- **Footer (left):** tabs "JARAYONDA" (In progress) and "TAYYOR" (Ready) with a count badge on the active tab (`KDSPage.vue:38-60`); switching resets new-order detection and reloads (`:360-365`, `useKdsOrders.ts:131-141`). Mute button (volume icon, aria "Ovozni yoqish/o'chirish") persisted (`:63-71`, `:149-161`); un-muting plays a test beep. Theme cycle button light -> dark -> blue, labels "Yorug' mavzu" / "Qorong'i mavzu" / "Ko'k mavzu" (light/dark/blue theme) (`:74-83`, `:165-186`); themes are CSS token overrides (`:439-509`).
- **Footer (center):** `AppClock` (`:86-88`).
- **Footer (right):** "Ustunlar soni" (Columns) selector 3/4/5/6/"Avto" (`:92-112`); "Ortga" (Back) -> `orders` (`:113-116`). There is **no logout** control on the KDS.
- **Ticket card (`OrderCard.vue`):** header `#display_id` + order-type pill from configurable labels `labelFor(order_type)` (`:4-8`, `:108-109`); cashier name, or "Telegram buyurtma" (Telegram order) plus a blue "Telegram" badge when the order came from the Telegram bot (`:11-18`, detection `:111-126`); timer "⏱ mm:ss" coloured green/amber/red (`:19`, `:130-140`); items list: product name, "×qty", round toggle button ○/✓ (aria "jarayonga qaytarish" / "tayyor deb belgilash" = return to in-progress / mark ready), optional item note in italics (`:28-57`). Toggle by tapping the button or double-clicking the row (`:34`, `:45`); disabled while the order is busy, when readiness is unknown, or for instant (no-prep) products (`:44`, `:99-104`). Done items are struck through (`:322-326`). Per-card error line (`:59`). Full-width footer button: "TAYYOR" (Ready) for PREPARING, "← JARAYONDA" (back to in progress) for READY, both show "YUKLANMOQDA..." (Loading) while busy (`:62-76`). The preparation-target label is commented out (`:22-25`, `:135`).
- **Item ready / unready:** `POST /orders/{id}/items/{item}/ready|unready` (`useKdsOrders.ts:247-265`). Unknown readiness -> message "Taomning tayyorlik holati noma'lum. Buyurtmalarni yangilang." (readiness unknown, refresh) and a refresh (`:251-255`). Undoing an instant product -> "Bu mahsulot tayyorlashni talab qilmaydi." (This product needs no preparation) (`:258-260`).
- **Whole order ready:** `POST /orders/{id}/ready` (`:267-274`); the response stamps all unready lines with the order `ready_at` (`:204-206`).
- **Reopen ("← JARAYONDA"):** first resolves `is_instant` for each ready line (from the item, else `GET /products/{id}`, cached per session, `:149-183`), then posts `unready` sequentially for kitchen (non-instant) lines; only if no line was ready and the order is READY does it `PATCH /orders/{id}/status {status:'PREPARING'}` (`:276-302`).
- **Concurrency rules:** one fetch in flight shared by poll + SSE (`:73-82`); polls are skipped while any mutation is pending (`:74`); per-order busy lock until the reconciliation fetch finishes (`:221-245`, `:120-127`); stale responses are dropped via `sequence`/`view` counters (`:94`, `:117`, `:186`). Errors from the server are shown only if plain text without `<`/`>`, max 240 chars (`:41-48`).
- **Telegram-origin enrichment:** for tickets with no cashier and no explicit source, the page fetches `GET /orders/{id}` once and checks `user.email` against `^tg-.+@telegram\.local$` (`KDSPage.vue:242-294`). Results are cached per order id for the page session.
- **Preparation timer and colours (`src/utils/kdsPreparation.ts`):** elapsed = now - `created_at` (frozen at `ready_at` for READY) (`:150-167`). Target = the longest target among unfinished, non-instant, non-cancelled items, matched by **hard-coded product-name rules** (hot dog 3-4 min, burgers 6-20, pizza 15-20, fries 3, strips 7-8, wings 8-9, nuggets 5-6, file 7-8, chicken big 10-11) (`:50-90`), names normalized NFKD/lower-case (`:92-101`). Green <= target, amber <= 150 %, red above (`:135-147`). Unknown products are untracked (neutral colour). Each PREPARING card ticks every 1 s (`OrderCard.vue:142-176`).
- **New-order beep:** on the PREPARING tab, any order id not seen on the previous load triggers one 880 Hz sine beep, 0.25 s, gain 0.4 via Web Audio (`KDSPage.vue:298-334`, `:343-356`); the first load after mount or tab switch is silent. Audio is unlocked on the first pointer/keyboard gesture (`:388-395`, `:405-408`).
- **Refresh sources:** mount, 3 s `setInterval` (`:371-384`, `:410-411`), every SSE order event (`:399-403`), after each mutation (`useKdsOrders.ts:242`).

### 1.8 Customer display on the second monitor (`src/pages/ClientDisplayPage.vue`)

- **Window:** opened by the main process on the second monitor in kiosk/fullscreen, or as a framed 16:9 "preview" window from Settings (§3.3; `src-electron/electron-main.ts:86-152`). Route `/client-display` with `meta.fullscreen` (`routes.ts:48-53`), which hides the license warn banner and its padding (`LicenseWarnBanner.vue:26-31`, `MainLayout.vue:74-79`). Internet warning suppressed (`ClientDisplayPage.vue:154`).
- **Header:** date "10 Noyabr 2026" + weekday in Uzbek (`:24-27`, `:331-364`), company name centred, size small/medium/large/xlarge = 1.5/2/2.5/3 rem (`:28-36`, `:188-193`), flip clock HH:MM:SS animating each second (`:37-67`).
- **Standby (no session):** shown until the first successful fetch, and again after any 401/403: logo (settings `logoBase64` or bundled `assets/logo.png`), company name, "Xush kelibsiz" (Welcome), "Tizim tayyorlanmoqda…" (System is getting ready…) (`:72-83`, `:196-200`, `:428-433`).
- **Board:** two columns. "JARAYONDA" (In progress): white boxes with the zero-padded `display_id` in brand colour; empty state 🍳 "Buyurtmalar yo'q" (`:88-111`). "TAYYOR" (Ready): white boxes with ready-colour border and number; empty state ✨ "—" (`:117-140`). Newly ready numbers bounce 3 times (`:129`, `:736-749`). List enter/leave/move animations (`:771-807`).
- **"Order ready" takeover:** every order that newly appears in `finished` is queued; each shows full-screen for 2 s with gradient in ready colour, "BUYURTMA TAYYOR!" (ORDER READY!), the huge number and "Iltimos, buyurtmangizni oling!" (Please collect your order!), plus `notifier.wav` at full volume; 1 s gap between queued orders (`:4-20`, `:368-409`, `:440-466`). First load is silent (`:444`).
- **Data:** `GET /orders/client-display` with `validateStatus: () => true` so a 401 does not trigger the global logout redirect in this window (`:413-438`); 200 -> `data.processing[]`, `data.finished[]`; 401/403 -> standby; other statuses keep the last view. Refresh on mount, every 3 s (`:497-499`) and on every SSE order event (`:482-486`).
- **Auth:** this window has no login of its own. It boots its own kv hot cache and stays in sync through `kv:changed` broadcasts (`src/utils/storage.ts:33-41`), so the axios interceptor picks up the cashier's `auth_token` once someone logs in on the main window.
- **Settings:** reads display settings once via `window.electron.settings.getDisplay()` (`:291-304`) and live-updates via `clientDisplay.onSettingsUpdated` (`:308-321`, unsubscribed on unmount `:507-510`). Fields used: `companyName`, `logoBase64`, `titleFontSize`, `brandColor`, `readyColor`, `headerTextColor` (`:168-185`). Background = 145° gradient from brand colour to a lightened brand colour; ready column background = brand lightened 92 % (`:218-239`).
- Not present: cart/line items, totals (a `total_amount` hook exists but is never rendered, see defects), ads/slideshow, queue sounds other than "ready", any customer interaction.

### 1.9 Operator mode: the phone call link, renderer side (`src/stores/operator.ts` and components)

- **OperatorModeButton** (`src/components/OperatorModeButton.vue`), placed in the OrdersPage footer (`OrdersPage.vue:194`): 44 px headset icon. Short press toggles receiving on/off via `window.operator.start()/stop()` (`operator.ts:201-211`). Long press 650 ms, right-click, or holding Space/Enter opens the pairing QR (`OperatorModeButton.vue:21`, `:41-80`). Green when on; amber outline when on but the listener is not running or has an error (`:5-8`, `:112-120`); disabled while busy. Tooltip: "Operator ON/OFF · Bosish: yoqish/o‘chirish. Bosib turish: telefonni ulash (QR). · <error>" (press: on/off; hold: connect phone) (`:32-40`).
- **OperatorQrDialog** (`src/components/OperatorQrDialog.vue`): title "Telefonni ulash" (Connect phone), device name, 280 px QR (`:10-13`). QR content = `JSON.stringify(window.operator.pairing())` = `{version:2, id, name, url:"ws://<lan-ip>:8765?token=…", discoveryPort}` (`operator.ts:213-227`; `types/operator.ts:1-7`; ports per `docs/operator-link.md:25-38`, main side in §3.5). Hints: "Operator telefonida bir marta skanerlang. Ulanish shu kompyuter uchun saqlanadi." (Scan once on the operator phone; the link is saved for this PC); when mode is off "Qo‘ng‘iroqlarni olish uchun Operator rejimini yoqing." (Turn operator mode on to receive calls). Close via "Yopish", backdrop click or Esc.
- **Call state machine** (`operator.ts:296-404`): main sends `phone_role`, `call_state` (protocol 3 snapshot, max 10 calls), `call_start`/`call_end` (protocol 2), `phone_gone` on `operator:call-event`. The store keeps `phones[source] = {role, calls}`; `seenCalls` decides what is new (`:150`, `:359-385`); ended calls go to `recentCalls` (10 min, max 5, `operatorCalls.ts:5-6`, `:56-81`); names learned from calls or lookups go to `knownNames` (max 100, `operator.ts:245-253`). All of this is in memory only.
- **What appears on a call** (`operatorCalls.ts:122-135`): phone role `cashier` -> nothing, no lookup. Role `operator`: a call waiting behind another -> banner; a new ringing incoming call or a ringing/active outgoing call -> modal, unless order entry is active (create-order page or the customer panel `OrderDetailsDialog` is open, `operator.ts:241-243`) -> banner. Protocol 2 `call_start` always opens the modal (`:323-341`). Popups only when operator mode is on, a token exists and the route is not the picker/PIN (`:236-239`); navigating to `users`/`pin` clears popup, banner and QR (`:176-183`).
- **IncomingCallDialog** (`src/components/IncomingCallDialog.vue`): title = customer name or "Yangi mijoz" (New customer), formatted phone, chip "Kiruvchi/Chiquvchi qo'ng'iroq" (Incoming/Outgoing call) (`:5-19`). "Ochiq buyurtmalar" (Open orders) rows `#display_id · status · total so'm`; status labels Ochiq/Jarayonda/Tayyor/To'langan/Bekor qilingan (`:21-35`, `:72-81`); "open" = not cancelled and (unpaid or not READY) (`operator.ts:101-110`). Tapping a row only navigates to the orders list (`operator.ts:522-525`). Empty: "Ochiq buyurtmalar yo'q". Buttons "Yopish" (Close) and "+ Yangi buyurtma" (New order) -> `/create-order?phone=<raw>` (`:37-46`, `operator.ts:527-530`). Backdrop click closes. No ringtone.
- **IncomingCallBanner** (`src/components/IncomingCallBanner.vue`): non-blocking top-centre card, "📞 <phone> qo‘ng‘iroq qilmoqda" (is calling), "(kutmoqda)" (waiting), or "raqamiga qo‘ng‘iroq qilinmoqda" (outgoing) plus name line (`:1-27`, `:42-45`); "Ochish" (Open) turns it into the modal; X dismisses; buttons use `mousedown.prevent` so the field being typed in keeps focus (`:13-21`).
- **Customer lookup:** `GET /clients/lookup?phone=<+998…>` (`operator.ts:436-460`), cached per national number for 5 min, failures not cached, numbers shorter than 7 digits skipped (`:462-479`). A found name is pushed to the phones via `window.operator.customerName` (`:415-421`).
- **Call -> order:** the caller's number never reaches an order automatically. Only "+ Yangi buyurtma" (query `?phone=`) or a quick-fill chip in `OrderDetailsDialog` (`quickFillCalls`, `operator.ts:142-144`; consumer `OrderDetailsDialog.vue:334`) fills it. After `POST /orders/create`, CreateOrderPage calls `operator.notifyOrderCreated(phone, orderId, name)` (`CreateOrderPage.vue:749-752`), which drops the lookup cache entry and sends `operator:order-created` and `operator:customer-name` to main (`operator.ts:504-519`).
- **Persistence:** pairing (UUID, token) and the enabled flag are stored by the main process (`operator-link.json` under `%PROGRAMDATA%/AlphaPOS`, per `docs/operator-link.md:15-21`, confirmed in §3.5). The renderer reads them through `operator:status`/`operator:state` (`operator.ts:162-168`, `:184-198`).

### 1.10 Network status, internet warning and diagnostics

- **useNetworkStatus** (`src/composables/useNetworkStatus.ts`): one shared loop per window. Server probe `GET /healthz` every 8 s, 4 s timeout; any HTTP answer = reachable, >=500 = `server-error`, exception = `server-unreachable` (`:53-54`, `:66-109`). Internet probe `fetch('https://ya.ru/favicon.ico?_=<ts>', {mode:'no-cors', cache:'no-store'})` every 30 s, 4 s timeout (`:58-64`, `:111-139`). Re-probes on `online`/`offline`/`visibilitychange` (`:141-189`). Quality from latency: <80 ms "A'lo", <300 "Yaxshi", else "Sekin", unreachable "Aloqa yo'q" (`:218-234`).
- **InternetStatusIcon** (`src/components/InternetStatusIcon.vue`), OrdersPage footer centre (`OrdersPage.vue:178`): hidden while internet is up; amber `cloud_off` chip (optional label "Internet yo'q") with tooltip showing last probe time; tap re-probes (`:6-17`, `:33-37`).
- **InternetWarningDialog** (`src/components/InternetWarningDialog.vue`): main PC only (`MainLayout.vue:14-18`). Opens on an internet up->down transition, including at launch (`immediate: true`, `:88-117`). Text: "Internet aloqasi yo'q" (No internet) — the system keeps working on the local server and syncs to the global server when internet returns; shows "Asosiy kompyuter: <ip>" (`:19-49`). Buttons "Yopish" (Close: re-pops on the next drop) and "Bu seansda ko'rsatmaslik" (Don't show this session) (`:119-128`). Backdrop clicks ignored. Deferred while any page or dialog holds suppression (`useInternetWarningSuppress.ts:21-66`; holders: CreateOrderPage, PaymentConfirmationDialog, KDSPage, ClientDisplayPage).
- **NetworkDiagnostics** full-screen panel (`src/components/NetworkDiagnostics.vue`), mounted only by the user picker `IndexPage` (`IndexPage.vue:544-553`, v-if `showDiagnostics`): visible when the failure reason is `server-unreachable` (`:320-323`). Header: failure label, hint "Birinchi kirish uchun aloqani tiklang…" (restore the link to log in; change the IP or search), refresh (`:13-35`). Left: "Server IP manzil" input (placeholder 192.168.1.10) with always-visible `NumericKeyboard` with dot (`:42-68`); inline result; "Tozalash" (Clear), "Tekshirish" (Test: TCP probe to port 8000 with 2 s timeout via IPC, `:383-421`), "Saqlash" (Save: emits `save-ip`, the parent persists and reloads, `:423-428`). "Avtomatik qidirish" (Auto search): scans the first local IPv4 /24 for port 8000 via IPC, "Qidirishni boshlash" (Start), "To'xtatish" (Stop), found list with ms, tap to fill and auto-test, "Hech narsa topilmadi…" (nothing found) (`:117-173`, `:448-498`). Right: "Aloqa holati" (Connection status) LAN row with a "Wi-Fi" button (parent opens the OS Wi-Fi panel) and server row with IP and HTTP status (`:180-237`); "Yordam" (Help) with support phone (tap to copy) and a copyable one-line diagnostic bundle (`:240-268`, `:502-528`). Footer "Yashirish" (Hide) enabled only when cached users exist (`:273-283`, prop from `IndexPage.vue:549`).

### 1.11 Licence gate (`src/composables/useLicenseStatus.ts`, `LicenseBlockedScreen.vue`, `LicenseWarnBanner.vue`)

- **Polling:** `GET /api/licensing/status` every 30 s (4 s timeout); non-200 keeps the previous snapshot (`useLicenseStatus.ts:70-91`). Snapshot fields: `status` (UNREGISTERED/ACTIVE/SUSPENDED/EXPIRED; UNKNOWN client-side), `expires_at`, `last_heartbeat_at`, `grace_until`, `message`, `is_blocked`, `reason`, `balance`, `days_remaining`, `warn`, optional `tenant` (`:19-62`).
- **Instant block:** any API 503 whose body `code` starts with `license_` calls `applyLicenseRefusal` from the axios interceptor (`src/boot/axios.ts:131-139`), which sets `is_blocked`, reason, banner/message and tenant immediately and triggers a re-poll (`useLicenseStatus.ts:99-119`).
- **LicenseBlockedScreen** (non-dismissible, info-only, `:2-8`): icon (lock / sync_problem / settings_ethernet), title and subtitle by status, or by reason override for `license_offline_grace_exceeded` ("Litsenziya tekshiruvi muddati o'tdi") and `control_center_url_missing` ("Litsenziya serveri sozlanmagan") (`:145-214`). Rows: Holat (status), Tashkilot (org), Email, Muddati (expiry), Oxirgi aloqa (last heartbeat, offline-grace only), Qolgan kunlar (days left), Balans (balance) (`:36-72`); "Aloqa holati" rows for server (IP, latency) and internet (`:77-97`); server message; action hint telling the operator to activate in the server's "Alpha POS sozlash ilovasi" → "Litsenziya va obuna" (`:218-228`); "Qayta tekshirish" (Re-check) re-polls license, server and internet together (`:135-141`). No registration or setup wizard exists in the app, and main and secondary PCs show the same screen (only the IP differs).
- **LicenseWarnBanner:** fixed top amber bar when `warn && !is_blocked && !fullscreen route`: "Litsenziya muddati tugashiga N kun qoldi. Iltimos, hisobni to'ldiring." (N days left, please top up), else the server message, else "Litsenziya balansi tugayapti…" (`LicenseWarnBanner.vue:26-40`).

### 1.12 In-app update (`src/pages/UpdatePage.vue`, `src/composables/useAppUpdate.ts`)

- **Entry:** OrdersPage footer pill "Yangilanish mavjud" (Update available), shown when updater status is `available`/`downloading`/`downloaded` (`OrdersPage.vue:182-192`, `useAppUpdate.ts:72-74`); it pulses forever (`OrdersPage.vue:981-993`). Route `/update` has no permission meta (`routes.ts:35-41`).
- **State source:** a single reactive mirror of main's updater state, seeded with `updater.get()` and updated by `updater:state` pushes (`useAppUpdate.ts:29-54`); fields `status`, `currentVersion`, `version`, `releaseNotes`, `percent`, `error`.
- **Gate (locked):** header "Ortga" (Back) / "Ilova yangilanishi" (App update) / `v<current>` (`UpdatePage.vue:3-10`); hero "Yangilashni tasdiqlang" (Confirm the update); warning "Diqqat! … faqat texnik yordam (RetailFlow) yoki menejer nazorati ostida" (only under tech-support or manager supervision); "Yangi versiya mavjud: vX" (`:13-31`). Segmented "Menejer paroli" (Manager PIN) / "Texnik kod" (Tech code) (`:34-51`).
  - Manager: dropdown of managers from `GET /cashiers` filtered by `is_manager` or role MANAGER/ADMIN (`:224-235`), 4 PIN dots, keypad 1-9, C, 0, backspace (`:54-89`); "Davom etish" (Continue) posts `/auth-login {user_id, password:+pin}` and unlocks if the returned role is MANAGER/ADMIN; the token is discarded (`:259-292`). Errors: "Bu foydalanuvchi menejer emas" (not a manager), "PIN noto‘g‘ri yoki server bilan aloqa yo‘q" (wrong PIN or no server).
  - Tech: field with placeholder "RF-XXXXXX-XXXX", inline `VirtualKeyboard` with numbers, input upper-cased; compared client-side with kv `pos:techSupportCode` or the built-in `RF-UPDATE-2026` (`:92-114`, `:241-271`); error "Kod noto‘g‘ri" (wrong code).
- **Unlocked controls** (`:129-178`): current -> new version, release notes as plain text, then by status: downloading progress bar "Yuklab olinmoqda… N%"; downloaded "Yuklab olindi. O‘rnatishga tayyor." + "O‘rnatish va qayta ishga tushirish" (Install and restart) -> `updater.install()`; error text + "Qayta urinish" (Retry) -> `download()`; available "Yuklab olish" (Download); otherwise "Tekshirilmoqda…" / "Ilova so‘nggi versiyada." (up to date) + "Qayta tekshirish" (Check again). On mount: load managers, and `check()` if status is idle (`:298-302`). Unlock is not persisted; leaving the page relocks it.

### 1.13 Settings (managers and admins)

Where settings live, in short (details in section 4):
- **app-settings.json** (`%PROGRAMDATA%\AlphaPOS\app-settings.json`, per PC): `receipt`, `printer`, `display` objects, reached with `window.electron.settings.get*/save*` (`src-electron/settings-handler.ts:94-97`).
- **kv-store** (`%PROGRAMDATA%\AlphaPOS\kv-store.json`, per PC): `pos:*` keys, reached with `src/utils/storage.ts` `read`/`write`.
- **tweaks** (`tweaks.local.json` per PC; `tweaks.global.json` on the main PC, mirrored to `tweaks.global.cache.json` on other PCs over unauthenticated HTTP :8770), reached with `useTweak()` (`src/composables/useTweaks.ts`).
- **backend admin API** (`/api/admins/*`, `/api/couriers/*`): categories, products, users, roles, couriers.
- **localStorage**: `pos:virtualKeyboardEnabled` only (`src/boot/virtual-keyboard.ts:4-17`).

#### Settings shell (`src/pages/settings/SettingsLayout.vue`, route `/settings`, permission `settings.view`)
- Route `/settings` needs `settings.view`, and each child needs its own permission (`src/router/routes.ts:60-143`). The empty child redirects to `settings-receipt` (`routes.ts:65-68`).
- **Header** (`SettingsLayout.vue:4-13`):
  - Hamburger button. Shown only in drawer mode, so below 1024 px (`railMode = $q.screen.gt.sm`, `:102`). The icon switches between `menu` and `close`.
  - Page title, taken from the menu label of the current route; falls back to "Sozlamalar" (Settings) (`:115-118`).
  - "Ortga" (Back) button. It always goes to the `orders` route, not the previous page (`:166-168`).
- **Sidebar** (`:22-49`, `:129-148`), headed "Sozlamalar". It is a persistent left rail at 1024 px and wider, and a slide-in drawer with a dimmed, blurred backdrop below that (`:17-19`, `:483-489`). Entries, each with the permission it needs:
  1. "Chek sozlamalari" (Receipt settings), `receipt.manage`
  2. "Printer sozlamalari" (Printer settings), `printer.manage`
  3. "Displey sozlamalari" (Display settings), `display.manage`
  4. "Buyurtma turlari" (Order types), `display.manage`
  5. "Promokod" (Promo code / discount), `display.manage`
  6. "Kategoriyalar" (Categories), `categories.manage`
  7. "Foydalanuvchilar" (Users), `users.manage`
  8. "Mahsulotlar" (Products), `products.manage`
  9. "Rollar va ruxsatlar" (Roles and permissions), `*`
  10. "Kuryer QR" (Courier QR), `users.manage`
  11. "Telegram hisobotlari" (Telegram reports), `telegram.manage`
  12. "Zaxira / sinxron" (Backup / sync), `display.manage`
  - Entries are filtered with `hasPermission(m.permission)` (`:146-148`). ADMIN sees all. MANAGER sees all except Roles (`usePermissions.ts:44-48`). CASHIER sees none (`usePermissions.ts:21,50`).
  - The active entry is highlighted with a chevron. Tapping an entry navigates and closes the drawer after 150 ms (`:159-164`). Any route change closes the drawer and hides the keyboard (`:392-395`).
- **On-screen keyboard for all settings pages** (`:56-83`, `:170-389`):
  - Document-level `focusin`, `focusout` and `mousedown` listeners are added on mount and removed on unmount (`:379-389`).
  - Focusing an `<input>` or `<textarea>` opens one of two keyboards:
    - **VirtualNumpad**, when `inputmode` is `numeric` or `decimal`, `type` is `number` or `tel`, or `data-numpad="true"` (`:171-183`).
    - **VirtualKeyboard** otherwise. It is given number keys when `data-keyboard-nums="true"` (`:329-332`).
  - No keyboard opens for `color`, `file`, `checkbox`, `radio`, `range` or `hidden` inputs, or for inputs with `data-no-keyboard="true"` (`:318-326`).
  - Both keyboards are teleported to `<body>` with z-index 500000 so they render above q-dialogs (`:59`, `:605-615`).
  - Keys are typed by editing the DOM value at the cursor and dispatching a synthetic `input` event, which updates v-model (`:237-304`).
  - Enter on the text keyboard blurs the input and clicks the `[data-kb-submit]` button of the enclosing `.q-dialog`, so a dialog form submits from the keyboard (`:226-234`).
  - Numpad has a "clear" key that empties the field (`:299-304`).
  - When a keyboard opens, the content gets 280 px bottom padding (`:52`, `:599-601`) and the focused input is scrolled into view after 350 ms if it would sit under the keyboard. The keyboard height is assumed to be 220 px (`:200-215`).
  - Both keyboards render only when `virtualKeyboardEnabled` is on. That flag lives in localStorage `pos:virtualKeyboardEnabled`, default ON (`src/boot/virtual-keyboard.ts:4-17`).
  - The layout `provide()`s `showKeyboard` and `hideKeyboard` to child pages (`:307-308`).

#### Receipt settings (`src/pages/settings/ReceiptSettings.vue`, `/settings/receipt`, `receipt.manage`)
- **Layout**: two columns, the form plus a 320 px preview column (`:576-581`). There is no responsive breakpoint.
- Values load from `window.electron.settings.getReceipt()` on mount (`:350-354`, `:395-402`). They are stored in `app-settings.json` → `receipt`, **per PC**.
- **Fields** (all are bound to one reactive `settings` object; nothing is saved until "Saqlash" is pressed):
  - **Logo**:
    - Toggle "Standart logoni ishlatish" (Use the standard logo), default `true` (`:14-20`).
    - When off: "Maxsus logo yuklash" (Upload a custom logo) shows an upload tile "Logo yuklash" (Upload logo) with the hint "PNG yoki JPG, max 2MB" (`:22-43`).
    - The file input accepts `image/png,image/jpeg,image/jpg`. Files over 2 MB are rejected with `alert('Logo hajmi 2MB dan oshmasligi kerak')` (Logo must not exceed 2 MB).
    - The file is read with `FileReader.readAsDataURL` into `settings.logoBase64`, the full data URL, with no resize or compression (`:545-562`).
    - A thumbnail (200×100) has an × button that sets `logoBase64 = null` (`:25-30`, `:564-566`).
  - **"Rahmat xabari" (Thank-you message)** (`:50-73`):
    - Toggle "Ko'rsatish" (Show), default `true`.
    - Text input "Matn" (Text), placeholder "Rahmat!". Default value "XARIDINGIZ UCHUN RAHMAT!" (THANK YOU FOR YOUR PURCHASE!) (`src/types/settings.ts:64`).
  - **"QR kod"** (`:76-135`):
    - Toggle "Ko'rsatish (Telegram bot / aksiyalar)" (Show: Telegram bot / promotions), default `false`.
    - Input "Havola yoki matn" (Link or text), placeholder `https://t.me/smartfood_bot`, hint "Havolani kiriting — QR avtomatik yaratiladi" (Enter the link; the QR is generated automatically).
    - A 120 px QR box shows the image, or "Yaratilmoqda…" (Generating…), the error "QR yaratib bo'lmadi" (Could not create QR), or the placeholder "Havola kiriting" (Enter a link).
    - Input "Sarlavha" (Caption), default "Telegram botimizga ulaning" (Join our Telegram bot).
    - Input "Tagidagi matn" (Text underneath), default "@smartfood_bot".
    - The QR is generated in the renderer with `qrcode` (`QRCode.toDataURL`, error correction M, margin 1, scale 8) (`src/utils/qr.ts:12-19`). It is stored as a PNG data URL in `settings.qrImageBase64`.
    - The QR is regenerated 250 ms (debounced) after `showQr` or `qrData` changes, and once on mount (`:365-393`). Turning QR off, or an empty link, clears the image.
  - **"Telefon raqam (pastki qism)" (Phone number, footer)** (`:138-173`):
    - Toggle "Ko'rsatish" (Show), default `true`.
    - "Sarlavha" (Title), default "FIKR BILDIRISH UCHUN TEL:" (Phone for feedback:).
    - "Telefon raqam" (Phone number), default "+998 90 205 50 80". Free text, no format validation.
  - **"Qo'shimcha matn" (Additional text)** (`:176-199`):
    - Toggle "Ko'rsatish" (Show), default `false`.
    - Textarea "Matn (Instagram, manzil va h.k.)" (Text: Instagram, address, etc.), 3 rows, multi-line.
- **Actions** (`:202-213`):
  - "Standartga qaytarish" (Restore defaults) asks with a native `confirm()` ("Barcha sozlamalarni standartga qaytarishni xohlaysizmi?", Reset all settings to default?). It resets the form only, so the user must still press Save (`:568-572`).
  - "Saqlash" / "Saqlanmoqda..." (Save / Saving...) calls `window.electron.settings.saveReceipt({...settings})`. It reports with a native `alert('Sozlamalar saqlandi!')` (Settings saved) or `alert('Xatolik: …')` (Error: …) (`:404-420`).
- **Preview column, "Ko'rinish" (Preview)** (`:217-280`):
  - "Test chop etish" / "Chop etilmoqda..." (Test print / Printing...) button. It first saves the receipt settings, ignoring the save result, then calls `window.electron.printer.test()` and alerts "Test chop etildi!" (Test printed!) or the error (`:523-543`).
  - The preview is a hand-written HTML mock of a sample delivery order rendered with `v-html` (`:441-521`):
    - Date `15.01.2025 · 14:30`, "Chek №123 · Yetkazib berish · Kassir Ismi" (Receipt No. 123 · Delivery · Cashier name).
    - A delivery block with a customer phone and an address.
    - Three items, plus one free promo item marked "Bepul" (Free) with promo code SMART10.
    - Subtotal, a 10% discount line, and the total "Jami 63 000 so'm".
    - The QR block, "BUYURTMA RAQAMI 123" (ORDER NUMBER 123), and the footer.
    - When the standard logo is on, the preview shows a text placeholder "LOGO" instead of the real default logo image (`:448`).
    - Entered text is HTML-escaped (`:432-439`).
  - **Per-part text size editor** (`:227-270`, `:311-347`):
    - Tapping a part of the preview (`[data-part]`) selects it. The parts are meta "Sarlavha (sana / kassir)" (Header: date / cashier), delivery "Yetkazib berish (mijoz / manzil)" (Delivery: customer / address), items "Mahsulotlar" (Products), total "Oraliq summa / chegirma" (Subtotal / discount), grand "Jami summa" (Grand total), orderno "Buyurtma raqami" (Order number), and footer "Pastki matn" (Footer text) (`src/composables/useReceiptSizes.ts:18-26`).
    - The panel shows "<part> — o'lcham" (size), a q-slider from 0.6 to 2.0 in steps of 0.05, a percentage readout, and a scope pill "Shu PC" (This PC) / "Hammasi" (All PCs).
    - With nothing selected, the hint reads "Matn o'lchamini o'zgartirish uchun chekdagi qismni bosing." (Tap a part of the receipt to change its text size.)
    - Size values are tweaks `receipt.size.<part>`, default 1, default scope **global**. They are written immediately on every slider change; the Save button is not involved (`useReceiptSizes.ts:31-35`).
    - The preview applies them through `--sz-*` CSS variables (`:320-326`, `:1203-1228`). The print path reads the same keys in the main process (`src-electron/print-handler.ts:11-15`; `RECEIPT_SIZE_KEYS` in `src-electron/receipt-template.ts:225-233` matches `RECEIPT_PARTS`).
- **Edge cases**:
  - A load failure only logs to the console, so the form silently shows the defaults (`:396-401`).
  - Saving with a custom logo off but `logoBase64` still set keeps the image in the JSON.

#### Printer settings (`src/pages/settings/PrinterSettings.vue`, `/settings/printer`, `printer.manage`)
- **Scope**: one printer per PC, stored in `app-settings.json` → `printer` (per PC). The page has no kitchen printer, no category-to-printer routing, no paper width and no copies setting. Paper is fixed at 80 mm (`src-electron/print-handler.ts:133`, `src-electron/html-to-image.ts:10`, `src-electron/receipt-template.ts:121-141`).
- **"Ulanish turi" (Connection type)** (`:16-35`): two big buttons.
  - "Tarmoq (IP)" (Network IP) → `connectionType = 'network'`.
  - "USB / Windows" → `'usb'`. On first selection it also loads the installed printer list (`:215-218`).
- **Network mode** (`:38-62`):
  - "IP manzil" (IP address), text, placeholder `192.168.123.100`. Validated live on input:
    - wrong shape: "IP manzil formati noto'g'ri" (IP format is wrong)
    - octet out of range: "IP manzil qiymatlari 0-255 orasida bo'lishi kerak" (values must be 0-255) (`:299-320`, `:221-230`)
  - "Port", `<input type="number">`, min 1, max 65535, placeholder 9100 (`:53-60`). There is no range check on save.
- **USB/Windows mode** (`:65-81`):
  - "Windows printeri" (Windows printer) is a `<select>`. The first option is "Standart printer (Windows)" (OS default, `''`); the rest come from `window.electron.printer.list()` (name, displayName, isDefault), with the default marked " — standart".
  - A refresh button (title "Yangilash", Refresh).
  - Empty-list hint "Printer topilmadi. Windowsda printer o'rnatilganini tekshiring." (No printer found. Check that one is installed in Windows.)
  - The list loads on mount when the saved type is usb (`:257`).
- **Connection status line** (`:83-86`, `:232-246`):
  - "Ulanish tekshirilmagan" (Not tested)
  - "Printer ulangan" (Printer connected)
  - "Printer topilmadi" (Printer not found)
- **"Test chop etish" / "Chop etilmoqda..." (Test print / Printing…)** (`:88-97`, `:283-297`):
  - Disabled while the network IP is invalid.
  - It **saves the printer settings first**, then calls `printer.test()` and sets the status line.
- **"Chek chop etish" (Receipt printing) — print policy** (`:102-115`):
  - Description: "Har bir buyurtma turi uchun chek qachon avtomatik chiqsin (avtomatik saqlanadi). Faqat ichimlik/tayyor mahsulotlardan iborat buyurtmalar avtomatik chiqmaydi — qo'lda chiqarish mumkin." (When the receipt prints automatically for each order type (saved automatically). Orders made only of drinks / ready products never auto-print; they can be printed by hand.)
  - Three `PrintPolicyRow` cards: HALL, PICKUP, DELIVERY, labelled with the editable order-type labels (`:187`).
- **Actions** (`:118-139`):
  - "Standartga qaytarish" (Restore defaults) asks with a native `confirm` and resets the form only.
  - "Saqlash" (Save) is disabled when network mode has an invalid IP (`:204`). It calls `settings.savePrinter({...settings})` and reports with a native `alert` (`:263-281`).
- **Right info panel** (`:143-175`), static text only:
  - "Printer haqida" (About the printer) says the thermal printer must be networked, which contradicts the USB option.
  - "Maslahat" (Tips): port 9100, same network, firewall.
  - "Muammo bormi?" (Problems?): power, cable, IP.

#### Print policy row component (`src/components/PrintPolicyRow.vue`, used only by PrinterSettings)
- Card header (`:3-13`): the order-type label and a scope pill "Shu PC" (This PC) / "Hammasi" (All PCs). The pill sets the scope of both tweaks at once (`:58-64`).
- Two rows (`:15-29`), each a q-toggle; tapping the row also toggles it:
  - "To'lovdan oldin" (Before payment): print when the order is created.
  - "To'lovdan keyin" (After payment).
- Tweaks `print.<TYPE>.before` and `print.<TYPE>.after`, default scope **global** (`src/composables/usePrintPolicy.ts:28-34`). Defaults (`usePrintPolicy.ts:15-26`):

  | Type | Before | After |
  |---|---|---|
  | HALL | false | true |
  | PICKUP | true | true |
  | DELIVERY | true | true |

  The effective "after" is `after && !before` (`usePrintPolicy.ts:41-50`; `PrintPolicyRow.vue:51-57`). Turning "after" on switches "before" off. Turning "before" on only hides "after"; it does not clear it.
- Every toggle is written immediately; there is no Save button.
- Consumers:
  - `shouldPrintBefore` at order creation (`src/pages/CreateOrderPage.vue:766`, skipped when the order is all-instant).
  - `shouldPrintAfter` after payment (`src/components/PaymentConfirmationDialog.vue:894`).

#### Display settings (`src/pages/settings/DisplaySettings.vue`, `/settings/display`, `display.manage`)
- **Layout**: two equal columns, the form and a live preview (`:770-775`). There is no responsive breakpoint.
- Values load from `settings.getDisplay()` and the client-display status on mount (`:707-719`, `:746-753`).
- **Fields and where they are stored:**
  - **"Mijozlar displeyi" (Customer display)**, **"Avtomatik ochish" (Auto-open)** q-toggle (`:16-32`). Hint text:
    - on: "Yoqilgan: ikkinchi monitor ulansa, displey avtomatik ochiladi" (On: opens automatically when a second monitor is connected)
    - off: "O'chirilgan: ochiq displey yopiladi va avtomatik ochilmaydi" (Off: an open display is closed and never auto-opens)
    - Stored in `display.clientDisplayEnabled`, default `true`. It takes effect **only on Save**, even though the hint changes immediately.
  - **"Buyurtma sahifasi — kategoriyalar" (Order page — categories)**, "Kategoriyalar joylashuvi" (Category layout) segmented buttons (`:36-67`):
    - "Bir qator (scroll)" (One row, scroll) and "Ko'p qator" (Multiple rows).
    - **Saves immediately** to kv `pos:categoryLayout` (`'scroll'` default, or `'wrap'`) (`:581-584`; `src/composables/useCategoryLayout.ts:11-17,34-37`). Per PC.
    - Hint "Bir qator: kategoriyalar yon tomonga suriladi. Ko'p qator: hammasi bir nechta qatorda ko'rinadi." (One row: categories scroll sideways. Multiple rows: all are shown over several rows.)
  - **"To'lov ekrani" (Payment screen)** (`:70-125`):
    - "To'lov turlari joylashuvi" (Payment methods layout): "Tarmoq" (Grid, default) or "Vertikal" (Vertical). **Saves immediately** (`:588-590`).
    - "Tezkor summa tugmalari" (Quick-amount buttons) is an editable list:
      - Each entry is a numeric input (`inputmode="numeric"` with `data-keyboard-nums`, so the numpad opens), with an × button (aria "O'chirish", Delete).
      - "Qo'shish" (Add) appends 1000.
      - A separate "Saqlash" (Save) button, disabled unless the list is non-empty and every value is > 0 (`:591-602`).
    - Both values are stored in kv `pos:paymentPrefs` = `{methodsLayout:'grid', quickAmounts:[1000,5000,10000,50000,100000]}` (`src/composables/usePaymentPrefs.ts:17-22,52-56`). Per PC.
  - **"Kompaniya nomi" (Company name)** (`:128-165`):
    - "Nomi" (Name), text, maxlength 30, placeholder SMART FOOD.
    - "Shrift o'lchami" (Font size) radio cards "Kichik / O'rta / Katta / Juda katta" (Small / Medium / Large / Extra large) → `titleFontSize` small, medium, large (default) or xlarge (`:636-641`).
  - **"Logotip" (Logo)** (`:168-208`, `:604-627`):
    - The preview shows the image, or the built-in placeholder `src/assets/logo.png`.
    - "Rasm tanlash" (Choose image) accepts png, jpeg, svg and webp up to 1 MB. Larger files get `alert('Rasm hajmi 1MB dan oshmasligi kerak')` (Image must not exceed 1 MB).
    - "O'chirish" (Remove).
    - Hint: "Saqlash tugmasini bosing" (Press Save), or "Standart placeholder. PNG / JPG / SVG (≤ 1MB)."
    - Stored as a data URL in `display.logoBase64`. It is used on the login picker (`src/pages/IndexPage.vue:133-138`) and on the client display standby screen (`src/pages/ClientDisplayPage.vue:73`).
  - **"Asosiy rang" (Main colour)** (`:211-285`):
    - Colour picker plus a hex text box (maxlength 7, not validated).
    - "Tayyor ranglar" (Preset colours): 17 presets (`:652-670`).
    - "Avtomatik yaratilgan ranglar" (Auto-generated colours) swatches: Gradient, "Matn" (Text), "Tayyor fon" (Ready background), from `generateDisplayColors` (`src/types/settings.ts:150-167`).
    - Default `#3a5bdb`.
  - **'"Tayyor" bo'lim rangi' (Colour of the "Ready" section)** (`:288-334`): picker, hex and 8 presets. Default `#15935a`, but the preset labelled "Yashil (standart)" (Green, standard) is `#16a34a` (`:674`).
  - **"Sarlavha matn rangi" (Header text colour)**, "Rang tanlang (kompaniya nomi, sana, vaqt)" (Pick a colour: company name, date, time) (`:337-383`): picker, hex and 8 presets. Default `#ffffff`.
- **Actions** (`:386-407`):
  - "Standartga qaytarish" (Restore defaults) asks with `confirm` and resets the form only.
  - "Saqlash" (Save) calls `settings.saveDisplay({...settings})` and alerts "Sozlamalar saqlandi! Displey avtomatik yangilandi." (Saved! The display updated automatically.) (`:721-737`).
  - Side effects in the main process (`src-electron/settings-handler.ts:261-291`):
    - `display-settings-updated` is broadcast to every window, so the client display restyles live.
    - If `clientDisplayEnabled` changed, the client window is closed, or opened on the second monitor (`src-electron/electron-main.ts:305-315`).
- **Preview, "Ko'rinish" (Preview)** (`:411-531`):
  - A mini mock of the customer display: brand gradient, a fixed date "16 Yanvar 2025 / Payshanba", the company name at a scaled font size (`:644-649`), and time 14:30.
  - Two columns: "JARAYONDA" (In progress) with 05/06/07 in the brand colour, and "TAYYOR" (Ready) with 03/04 in the ready colour on the ready tint.
  - The mock does **not** show the logo or the standby screen.
  - Button (`:414-425`, `:755-766`):
    - Labels: "Displeyni ochish" (Open display); "Displeyni ko'rsatish" (Show display) when already open; "Yuklanmoqda..." (Loading) while busy.
    - It calls `clientDisplay.open()`, a manual open that ignores the auto-open toggle. Without a second monitor it opens a 16:9 framed preview window (`src-electron/electron-main.ts:106-122`, `:229-253`).
  - Status line (`:429-444`):
    - "Displey ikkinchi monitorda ochiq" (Open on the second monitor)
    - "Displey ko'rish rejimida ochiq" (Open in preview mode)
    - "Ikkinchi monitor topilmadi - ko'rish rejimida ochiladi" (No second monitor found; will open in preview mode)
    - Status is read only on mount and after Open; it is not polled.

#### Order types (`src/pages/settings/OrderTypesSettings.vue`, `/settings/order-types`, `display.manage`)
- Description: "Zal / S soboy / Dostavka nomlarini o'zgartiring. O'zgarish hamma joyda (buyurtmalar, kassa, KDS, chek) bir vaqtda qo'llaniladi." (Rename Hall / Takeaway / Delivery; the change applies everywhere at once: orders, till, KDS, receipt) (`:5-8`).
- Three text inputs, each maxlength 24, all required (non-empty after trim) (`:16-47`, `:80-85`):
  - "Zal (ichkarida)" (Hall, inside), default "Zal"
  - "Olib ketish (s soboy)" (Takeaway), default "Olib ketish"
  - "Yetkazib berish (dostavka)" (Delivery), default "Yetkazib berish"
- "Standartga qaytarish" (Restore defaults) resets the form with no confirm (`:105-107`).
- "Saqlash" (Save) writes kv `pos:orderTypeLabels` (`src/composables/useOrderTypes.ts:27-28,62-64`), then toasts "Saqlandi — barcha ekranlarda yangilandi" (Saved — updated on all screens) or "Saqlashda xatolik" (Save error) (`:87-103`).
- The receipt template in the main process reads the same key (`src-electron/receipt-template.ts:76`).
- The labels are **per PC**, although the text says "everywhere".
- The set of types is fixed to HALL, PICKUP and DELIVERY (`useOrderTypes.ts:19`). Types cannot be added, disabled or reordered.

#### Promo code / discount policy (`src/pages/settings/DiscountSettings.vue`, `/settings/discount`, `display.manage`)
- Title "Promokod sozlamalari" (Promo-code settings). Description: "Kassir promokod bera oladimi va buning uchun qaysi PIN so'ralishini belgilang. Menejerlar har doim PINsiz promokod bera oladi." (Choose whether a cashier may apply a promo code and which PIN is asked for it. Managers can always apply one without a PIN.) (`:4-8`).
- Toggle "Kassir promokod bera oladi" (Cashier may apply promo codes), default false (`:11-23`). Hint text:
  - on: "Yoqilgan: kassir promokod berishdan oldin PIN kiritadi" (On: the cashier enters a PIN first)
  - off: "O'chirilgan: faqat menejer promokod bera oladi" (Off: only a manager can)
- When the toggle is on: "Promokod PIN (4 raqam)" (Promo-code PIN, 4 digits) (`:25-52`).
  - If a PIN is already set, it shows "PIN o'rnatilgan ••••" (PIN is set) and a "PINni o'zgartirish" (Change PIN) button.
  - Otherwise, or while changing, it shows a 4-digit numeric field that strips non-digits (`:94-96`). The numpad opens through `inputmode` and `data-keyboard-nums`. There is a "Bekor" (Cancel) button, and the hint "Kassir promokod berganda shu PIN so'raladi." (This PIN is asked when a cashier applies a promo code.)
- "Saqlash" (Save) is valid only if the toggle is off or the PIN is 4 digits (`:90-92`). It writes kv `pos:discountPolicy` = `{cashierAllowed, pin}`, **with the PIN in plaintext** (`src/composables/useDiscountPolicy.ts:13-20,43-45`), and toasts "Saqlandi" (Saved) or "Saqlashda xatolik" (Save error) (`:98-113`). Per PC.
- Consumer: `src/components/PaymentConfirmationDialog.vue` (§1.3).

#### Categories (`src/pages/settings/CategoriesSettings.vue`, `/settings/categories`, `categories.manage`)
- **Header**: "Kategoriyalar" (Categories) with "N ta" (N items), and "Qo'shish" (Add) (`:4-13`).
- **States**:
  - "Yuklanmoqda..." (Loading).
  - Empty: "Kategoriyalar yo'q / Birinchi kategoriyani qo'shing" (No categories / Add the first one) with a "Kategoriya qo'shish" (Add category) button (`:16-30`).
- **Grid**: a `vuedraggable` grid with a 300 ms animation (`:33-67`).
  - Each card shows a colour bar and dot from `colors[0]` (fallback `#e2e5e9`), the name, a status badge "Faol" / "Nofaol" (Active / Inactive, read-only) and a drag icon.
  - The **whole card** is both the drag handle and the tap target. Tapping opens edit; a 100 ms `isDragging` guard prevents a tap firing after a drag (`:292-293`, `:373-383`).
  - Dropping saves the order: sort_order is set locally to the index, then `POST /api/admins/categories/reorder` is sent with `{orders:[{id, sort_order}]}`. It toasts "Tartib saqlandi" (Order saved). On error it toasts "Tartibni saqlashda xatolik" (Error saving order) and refetches (`:378-405`).
- **Create/edit dialog**, titled "Kategoriyani tahrirlash" / "Kategoriya qo'shish" (Edit / Add category) (`:70-169`):
  - "Nomi" (Name), maxlength 50, placeholder "Kategoriya nomi" (Category name). It is autofocused after 100 ms, which opens the keyboard.
  - "Rang" (Colour): a "no colour" chip, 16 presets (`:241-258`), a colour picker and a hex box.
  - "Ko'rinishi" (Preview) chip.
  - Footer: "O'chirish" (Delete, edit only) and "Saqlash" / "Qo'shish" (Save / Add) with `data-kb-submit`, disabled while the name is empty.
  - Delete confirm dialog: "Kategoriyani o'chirish" (Delete category), with "Bekor qilish" (Cancel) and "O'chirish" (Delete) (`:172-194`).
- **Not editable here**: status, slug, description (in the type at `:205-213` but not in the form).
- **Toasts**:
  - "Kategoriyalarni yuklashda xatolik" (Load error)
  - "Kategoriya yangilandi" (Updated)
  - "Kategoriya qo'shildi" (Added)
  - "Xatolik yuz berdi" (Error; generic, the backend message is dropped)
  - "Kategoriya o'chirildi" (Deleted)
  - "O'chirishda xatolik" (Delete error)

#### Products (`src/pages/settings/ProductsSettings.vue`, `/settings/products`, `products.manage`)
- **Header**: "Mahsulotlar" (Products) with the filtered count "N ta" (N items), and "Qo'shish" (Add) (`:4-13`).
- **Category filter tabs**: "Barchasi" (All) plus one tab per category, tinted with its colour (`:16-36`).
- **States**:
  - Loading.
  - Empty: "Mahsulotlar yo'q" (No products) with "Bu kategoriyada mahsulot yo'q" (No products in this category) or "Birinchi mahsulotni qo'shing" (Add the first product), and a "Mahsulot qo'shish" (Add product) button (`:39-53`).
- **Grid** (`:56-70`): one card per product with the name, price "N so'm" (`toLocaleString('uz-UZ')`) and a colour bar. Tapping opens edit. There is **no search** and no virtualization; it renders up to 500 cards.
- **Dialog**, "Mahsulotni tahrirlash" / "Mahsulot qo'shish" (Edit / Add product) (`:73-203`):
  - "Nomi" (Name), maxlength 100.
  - "Narxi (so'm)" (Price in so'm), a text field with `inputmode="numeric"` (numpad). It strips non-digits and reformats with grouping as you type, integers only (`:320-328`).
  - "Kategoriya" (Category), a chip selector. Required; defaults to the current tab or the first category (`:370`).
  - "Rang (ixtiyoriy)" (Colour, optional): none, 10 presets (`:268-272`) and a colour picker. There is no hex box.
  - "Ko'rinishi" (Preview) card.
  - Footer: "O'chirish" (Delete) with confirm "Mahsulotni o'chirish" (Delete product), and "Saqlash" / "Qo'shish" (Save / Add) with `data-kb-submit`.
  - Valid only when the name is set, price > 0 and a category is chosen (`:306-312`). A free (0-price) product cannot be created.
- **Not editable in the POS**: image, description, status, `is_instant` (drinks / ready-made flag that suppresses auto-print, read from `/products` by `src/composables/useInstantProducts.ts`), modifiers, sort order.
- **Errors**: save shows the backend `response.data.message` or "Xatolik yuz berdi" (Error) (`:432-436`). Delete error is generic.

#### Users (`src/pages/settings/UsersSettings.vue`, `/settings/users`, `users.manage`)
- **Header**: "Foydalanuvchilar" (Users) with "N ta" (N items), and "Qo'shish" (Add). Add is disabled when the API reports 404 (title "Backend hali tayyor emas", Backend not ready yet) (`:4-19`).
- **404 fallback banner**, "Foydalanuvchilarni boshqarish hali mavjud emas" (User management not available yet) (`:21-32`, `:347-351`, `:491-496`). It tells the user to manage users in the Django admin at `http://<server>:8000/admin/`.
- **States**: loading; empty "Foydalanuvchilar yo'q / Birinchi foydalanuvchini qo'shing" (No users / Add the first user) (`:35-49`).
- **Grid**: user cards with an initials avatar, full name and a coloured role chip; tap to edit (`:52-70`). Role labels: Admin, Menejer (Manager), Kassir (Cashier), Ofitsiant (Waiter), Foydalanuvchi (User) (`:327-333`). **CHEF is not handled**, so it shows the raw value.
- **Dialog**, "Foydalanuvchini tahrirlash" / "Foydalanuvchi qo'shish" (Edit / Add user), two columns (`:73-216`):
  - Left column:
    - "Ism" (First name), required, max 50.
    - "Familiya" (Last name), required, max 50.
    - "Email": shown and required (regex check) **only for MANAGER** (`:110-120`, `:363`, `:422`).
    - "Rol" (Role) buttons: Menejer (Manager), Kassir (Cashier, default) and Ofitsiant (Waiter) (`:319-323`). ADMIN and CHEF cannot be created here.
  - Right column, PIN:
    - Label "PIN kod" (required on create), or "Yangi PIN (bo'sh = o'zgarmaydi)" (New PIN; empty = unchanged) on edit.
    - A 4-dot display that also accepts the physical keyboard: digits, Backspace, Delete/Escape to clear (`:150-164`, `:469-480`).
    - An on-screen 3×4 pad: 1-9, C, 0, ⌫ (`:167-186`).
  - Footer: "O'chirish" (Delete, edit only) with confirm "Foydalanuvchini o'chirish" (Delete user) (`:219-236`), and "Saqlash" / "Qo'shish" (Save / Add) with `data-kb-submit`, disabled until valid (`:418-436`).
- **Save** (`:547-605`): POST to create or PATCH to update. The password is sent only when the PIN is 4 digits; the email only for managers. It toasts "Foydalanuvchi yangilandi / qo'shildi" (User updated / added) or the backend message, then refetches.
- **Login QR**: when the role is WAITER or CASHIER and a 4-digit PIN was typed, the "Kirish QR kodi" (Login QR code) dialog opens (`:239-279`, `:391-415`).
  - QR content is `JSON {v:1, server, email, password: <PIN>, branch: branch_id||'main', mode: 'waiter'|'counter'}`.
  - The dialog shows the name and the hint "Alfa Waiter ilovasida ushbu kodni skaner qiling" (Scan this code in the Alfa Waiter app).
  - It shows the **email and PIN in plain text**, with the warning "Bu kodda parol bor — faqat ofitsiantga ko'rsating, boshqaga bermang." (This code contains the password; show it only to the waiter.) The close button is "Tayyor" (Done).
  - `server` is `http://<first local IPv4 of THIS PC>:8000`, falling back to the configured IP (`:377-389`).
  - With no email: toast "Email topilmadi — QR yaratib bo'lmadi" (Email not found; QR could not be created).
- **Not available**: search, status toggle, branch selection, last-login display (`last_login_at` is typed but unused).

#### Roles and permissions (`src/pages/settings/RolesSettings.vue`, `/settings/roles`, `*` (admin only))
- **404 fallback banner**, "Rollar moduli hali mavjud emas" (Roles module not available yet) (`:4-14`).
- **Header**: "Rollar va ruxsatlar" (Roles and permissions). Subtitle: "Har bir rol uchun yoqilgan amallarni belgilang. Oʻzgarishlar saqlangach, bu roldagi xodimlar keyingi kirishidan boshlab ta'sir koʻradi." (Tick the allowed actions per role; staff in the role are affected from their next login after saving.) "Saqlash" (Save) is enabled only when there are changes (`:16-33`, `:150-154`).
- **Role tabs**: role name and permission count. Switching with unsaved changes asks with a native `confirm('Saqlanmagan oʻzgarishlar bor. Davom etamizmi?')` (Unsaved changes; continue?) (`:39-52`, `:156-165`).
- **Permission groups**, grouped by `permission.group` (`:55-84`, `:140-148`):
  - Each group header has a "Hammasini tanlash" / "Hammasini olib tashlash" (Select all / Remove all) toggle.
  - Each permission is a native checkbox showing its label and key.
- **Save**: `PATCH /api/admins/roles/{name}` with `{permissions}`, then a native `alert('Saqlandi')` (Saved) or `alert('Saqlashda xatolik')` (Save error) (`:225-247`).
- Empty or failed load shows "Hech qanday rol topilmadi." (No roles found) (`:87`).

#### Courier QR (`src/pages/settings/CourierQrSettings.vue`, `/settings/courier-qr`, `users.manage`)
- **Layout**: two columns, the form plus a 360 px result column; it stacks below 760 px (`:232`, `:269`).
- **Header**: "Kuryer akkaunti va login QR" (Courier account and login QR). Description: "Kuryerni shu yerdan yarating. Tizim Alfa Courier ilovasiga kirish uchun bir martalik, qisqa muddatli QR kod beradi." (Create the courier here; the system issues a one-time, short-lived QR for logging into the Alfa Courier app.) (`:5-12`).
- **"Mavjud kuryer uchun yangi QR" (New QR for an existing courier)** (`:14-30`):
  - Lists couriers from the new courier API only (`source === 'courier-api'`) (`:126`), each with name and phone, or "Telefon kiritilmagan" (No phone).
  - Tapping one sends `POST /api/couriers/{id}/regenerate`.
- **"Yangi kuryer" (New courier)** form (`:32-54`). The fields are **buttons that select a target, not real inputs**:
  - "Ismi" (First name)
  - "Familiyasi (ixtiyoriy)" (Last name, optional)
  - "Kuryer telefoni" (Courier phone), with a fixed +998 prefix and 9 digits, shown as `XX XXX XX XX` (`:128-136`)
  - An embedded keyboard types into the active field (`:57-65`, `:140-152`): `NumericKeyboard` for the phone, otherwise an inline `VirtualKeyboard` with a number row.
  - "Akkaunt va QR yaratish" / "Yaratilmoqda..." (Create account and QR / Creating…) needs a first name and a 9-digit phone (`:138`, `:173-197`).
- **Result panel** (`:68-90`):
  - The QR of `JSON.stringify(data.qr)`, where `qr` is `{v:2, type:'courier_login', server, token, expires_at}`, plus the name and phone.
  - "<HH:MM> gacha skaner qiling" (Scan before HH:MM).
  - Hint "Alfa Courier ilovasida ushbu kodni skaner qiling" (Scan in the Alfa Courier app). Warning "QR bir marta ishlaydi. Uni faqat shu kuryerga bering." (The QR works once; give it only to this courier.)
  - Empty state: "Kuryer ma'lumotlarini kiriting va QR yarating." (Enter the courier's details and create a QR.)
  - The QR stays on screen after it expires.
- **Toasts**: "Kuryer akkaunti va QR tayyor" (Courier account and QR ready), "Yangi login QR tayyor" (New login QR ready), or the error message (`:189-193`, `:216-220`).

#### Telegram reports (`src/pages/settings/TelegramReportsSettings.vue`, `/settings/telegram-reports`, `telegram.manage`)
- **Heading**: "Telegram hisobotlari" (Telegram reports). Description: "Buyurtmalar asosiy kompyuterda muddatsiz saqlanadi…" (Orders are stored indefinitely on the main computer; view sales, cashiers and orders securely via Telegram).
- A badge shows "Asosiy kompyuter" (Main computer) or "Qo'shimcha kassa" (Secondary till) (`:3-15`). The role comes from the renderer's loopback check (`src/composables/useDeviceRole.ts:16-30`).
- **Secondary PC**: only an info card, "Telegram botni asosiy kompyuterda sozlang" (Set up the bot on the main computer). It shows the configured server IP and explains that the main PC must use `127.0.0.1` (`:17-31`).
- **Loading and error**: "Hisobot xizmati tekshirilmoqda…" (Checking the report service). Error card: "Telegram hisobotlarini ochib bo'lmadi" (Could not open Telegram reports) with "Qayta tekshirish" (Check again) (`:33-48`).
- **Notices**: a dismissable error banner and a success banner (`:51-59`).
- **Health tiles** (`:61-85`):
  - stored order count, "buyurtma" (orders)
  - bot state: "Ishlayapti" / "To'xtagan" / "Ulanmagan" (Running / Stopped / Not connected)
  - "navbatdagi yangilanish" (queued refreshes)
- **"Telegram bot" card** (`:87-177`). Subtitle: "Token Windows himoyalangan xotirasida shifrlanadi va qayta ko'rsatilmaydi." (The token is encrypted in Windows protected storage and never shown again.) Status dot: Online / Offline / Ulanmagan (Not connected).
  - Not configured, or replacing the token:
    - Guide step 1: create a bot with @BotFather, name "Alfa POS Daily Reports", username ending in "bot".
    - Guide step 2: paste the token; name, description, avatar and commands are set automatically.
    - "Bot tokeni" (Bot token) is a password field with a show/hide eye. It has **`data-no-keyboard`**, so no on-screen keyboard opens. Enter submits.
    - "Tekshirish va ulash" (Verify and connect) needs 20 or more characters and calls `reports.connectTelegram(token)`.
    - "Bekor qilish" (Cancel).
  - Configured:
    - Bot name (fallback "Alfa POS Daily Reports") and @username.
    - "Tokenni almashtirish" (Replace token).
    - "Uzish" (Disconnect) asks `confirm` "Bot tokeni va Telegram ulanishini ushbu kompyuterdan o'chirasizmi?" (Remove the bot token and Telegram link from this computer?) and calls `reports.disconnectTelegram()` (`:534-541`).
- **"Hisobot egasini ulash" (Pair the report owner)** card, shown only when a bot is configured (`:179-223`). Subtitle: "Faqat bitta tasdiqlangan shaxs restoran savdosini ko'ra oladi." (Only one verified person can see the restaurant's sales.)
  - Paired: initials avatar, name, @username, "<date> da ulangan" (paired at <date>), and "Ulanishni bekor qilish" (Unpair), which asks `confirm` then calls `reports.unpair()`.
  - Not paired: the text "Bir martalik havola 10 daqiqa ishlaydi…" (A one-time link works for 10 minutes; open it in your Telegram and press Start).
    - "Xavfsiz ulanish havolasini yaratish" (Create secure pairing link) calls `reports.createPairing()`, which returns `{url, expiresAt}`. The page draws a 220 px QR of the URL (`:543-555`).
    - It shows the link with "Havolani nusxalash" (Copy link, via `navigator.clipboard`) and "<date> gacha amal qiladi" (valid until <date>).
    - Pairing is detected by the 5 s status poll. The pairing UI then clears and shows "<name> muvaffaqiyatli ulandi" (<name> connected successfully) (`:461-475`).
- **"Avtomatik kunlik hisobot" (Automatic daily report)** card, shown only when configured (`:225-285`):
  - "Har kuni yuborish" (Send daily) checkbox switch, with "Vaqt mintaqasi: Asia/Tashkent" (Time zone: Asia/Tashkent).
  - "Hisobot vaqti" (Report time) is `<input type=time min=03:00 max=23:59>` with `data-no-keyboard`, disabled when daily is off.
  - Hint: "Standart 03:10 — ish kuni 03:00 da tugagandan keyin…" (Default 03:10, after the business day ends at 03:00; earlier times can't be chosen).
  - "Saqlash" (Save, when there are changes) calls `reports.savePreferences({dailyEnabled, dailyTime, performanceLoggingEnabled})`.
  - "Sinov hisobotini yuborish" (Send a test report) needs a paired owner and calls `reports.sendTest()`.
  - Renderer defaults before the first status: dailyEnabled true, dailyTime "03:10", performanceLoggingEnabled false (`:444-448`).
- **"Backend javob tezligi" (Backend response speed)** card, always shown on the main PC (`:287-369`):
  - Switch "Tezlik jurnalini yoqish" (Enable speed log), with "So'rov matni va maxfiy ma'lumotlar yozilmaydi." (Request bodies and secrets are not recorded.)
  - Stats: "So'rovlar" (Requests), "O'rtacha" (Average), P95, "Eng sekin" (Slowest), "Xatolar" (Errors), "Fayl hajmi" (File size).
  - "Saqlash" (Save) uses the same `savePreferences` and the same changed-flag as the daily card.
  - "Statistikani Telegramga yuborish" (Send stats to Telegram) needs a paired owner and at least one request. It asks `confirm` with the count and owner name, then calls `reports.sendBackendPerformanceStats()`.
  - Privacy note naming the log file name.
- **"Mahalliy savdo bazasi" (Local sales database)** card (`:371-416`):
  - Grid: "Buyurtmalar" (Orders), "Baza hajmi" (Database size), "Birinchi yozuv" (First record), "Oxirgi yozuv" (Last record), "Oxirgi sinxronlash" (Last sync), "Navbat" (Queue).
  - `lastError` box.
  - "Hozir sinxronlash" (Sync now) calls `reports.refreshNow()`.
  - Note "Avtomatik o'chirish yo'q — tarix muddatsiz saqlanadi." (No automatic deletion; history is kept indefinitely.)
- **Polling**: on the main PC, `reports.status()` runs every 5 s while the page is open and is cleared on unmount (`:648-659`).
- Dates display with `Intl` 'uz-UZ' in the Asia/Tashkent zone (`:633-646`).

#### Backup / sync (`src/pages/settings/BackupSettings.vue`, `/settings/backup`, `display.manage`)
- Title "Zaxira / sinxron" (Backup / sync). Description: "Sozlamalarni boshqa kompyuterga ko'chiring yoki saqlang. Global sozlamalar asosiy kompyuter orqali barcha kassalarga tarqaladi." (Move settings to another computer or save them; global settings spread to all tills through the main computer.) (`:4-8`).
- **"Bu kompyuter" (This computer)** (`:11-30`):
  - Badge "Asosiy kompyuter (server)" (Main computer) or "Qoʻshimcha kassa" (Secondary till). This comes from the main-process tweak state `isMainPc`, which is `false` until `tweaks:get` resolves (`src/composables/useTweaks.ts:20-24,119-126`).
  - "Backend IP: <ip>". The fallback "sozlanmagan" (not set) never shows, because `useDeviceRole` defaults to 127.0.0.1.
  - Role hint text (main = source of truth; secondary = restart after an IP change).
- **"Eksport / Import"** (`:33-53`):
  - Description: "Barcha sozlamalar (shu kompyuter + global) bitta JSON faylga saqlanadi…" (All settings, this PC plus global, go into one JSON file; import on another computer.)
  - "Eksport qilish" (Export) opens a native save dialog with the default name `alphapos-sozlamalar.json`.
  - "Import qilish" (Import) opens a native open dialog (`src-electron/tweaks-handler.ts:271-305`).
  - Toasts: "Eksport qilindi" (Exported), "Bekor qilindi" (Cancelled), "Import qilindi — ilovani qayta ishga tushiring" (Imported; restart the app), "Eksport xatosi" (Export error), "Import xatosi" (Import error) (`:68-92`).
  - **Only tweaks are exported** (see defects).

#### How a tweak scope works (`src/composables/useTweaks.ts`, `src-electron/tweaks-handler.ts`)
- `useTweak(key, default, defaultScope)` (`useTweaks.ts:64-108`):
  - **Reads**: the scope comes from the shared map `global.scopes[key]`, falling back to the default scope. The value then comes from `global.values` or `local.values` (`:71-78`).
  - **Writes** are optimistic in the renderer. They go to `tweaks:setLocal` (this PC) or `tweaks:setGlobal`. On a secondary PC, `setGlobal` is an HTTP POST to `http://<main IP>:8770/settings` (`useTweaks.ts:79-89`; `tweaks-handler.ts:211-268`).
- `setScope` copies the current value into the target store and records the scope **in the shared global map** (`useTweaks.ts:94-105`).
- The renderer state loads lazily: `init()` runs on the first `useTweak`/`readTweak` call (`useTweaks.ts:49-56`).
- The main PC serves the global tweaks on 0.0.0.0:8770 with no authentication. Secondary PCs poll it every 30 s (`tweaks-handler.ts:112-156,308-311`); see §3.7.

## 2. Backend calls

### 2.0 Conventions and endpoint index

**Conventions for every renderer call** (`src/boot/axios.ts`):

- **Client.** One axios instance. Base URL `http://<pos:IpAdress>:8000` (default `127.0.0.1`), 10 s timeout. `Authorization: Bearer <auth_token>` is read synchronously from the kv hot cache (`:16-18`, `:71-83`, `:103-104`).
- **Envelope.** Responses use `{success, message, data}` (`docs/backend-requirements.md:18-23`); the code reads `res.data.data`.
- **HTTP 401** deletes `auth_token` and `auth_user` and sends that window to the user picker (`:122-130`). The kv change is broadcast, so **every** window loses the session.
- **HTTP 503 with `code: license_*`** shows the licence lock screen at once (`:131-140`).
- **"VS"** in the tables means the call passes `validateStatus: () => true`. axios then never throws, the 401/503 handlers above do not run, and the code checks `res.status` itself.
- **Response-time logging** is optional. When it is on (main PC only), every response is timed and sent to the main process over IPC (`:47-66`, `:109-120`; §3.6).
- **Main-process calls** (§2.4) use Node `fetch` with the current kv `auth_token` and the main window's User-Agent. Django binds a session to its User-Agent (`src-electron/electron-main.ts:360-367`).
- **Real-time.** The only stream is the SSE `GET /orders/stream?token=<bearer>`. No WebSocket goes to the backend; the only WebSocket is the operator phone link, served by the POS itself (§3.5).

**Endpoint index.** About 58 distinct method + path pairs on the Django backend. Each table below lists every call site.

| Domain | Endpoints | Section |
|---|---|---|
| Session | `GET /cashiers`, `POST /auth-login`, `POST /auth-logout`, `GET /auth-me` (main process) | 2.1, 2.2, 2.4 |
| Shift | `GET /shifts/current`, `POST /shifts/start`, `POST /shifts/end` | 2.1 |
| Catalogue | `GET /categories`, `GET /products`, `GET /products/{id}`, `GET /payment-methods` | 2.1, 2.2 |
| Orders | `GET /orders`, `GET /orders/{id}`, `POST /orders/create`, `PATCH /orders/{id}/type`, `POST /orders/{id}/pay` (Idempotency-Key), `POST /orders/{id}/cancel`, `POST /orders/{id}/apply-discount`, `POST /orders/{id}/remove-discount`, `POST /orders/{id}/courier` (legacy) | 2.1 |
| Kitchen | `POST /orders/{id}/ready`, `PATCH /orders/{id}/status`, `POST /orders/{id}/items/{itemId}/ready`, `POST /orders/{id}/items/{itemId}/unready` | 2.2 |
| Display and stream | `GET /orders/client-display`, `GET /orders/stream` (SSE) | 2.2 |
| Telegram print jobs | `POST /orders/print-jobs/claim`, `POST /orders/print-jobs/{token}/ack`, `POST /orders/print-jobs/{token}/fail` | 2.1 |
| Customers | `GET /clients/lookup` | 2.1, 2.2 |
| Couriers | `GET /api/couriers/`, `GET /couriers` (legacy), `POST /api/couriers/assign`, `POST /api/couriers/create`, `POST /api/couriers/{id}/regenerate` | 2.1, 2.3 |
| Cash drawer expenses | `GET` and `POST /api/cashbox/shifts/{id}/expenses/`, `GET` and `POST /api/cashbox/categories/`, `GET /api/cashbox/recipients/search/` | 2.1 |
| Admin | `/api/admins/categories` (`GET`, `POST`, `PUT`, `DELETE`, `POST …/reorder`), `/api/admins/products` (`GET`, `POST`, `PUT`, `DELETE`), `/api/admins/users` (`GET`, `POST`, `PATCH`, `DELETE`), `GET /api/admins/permissions`, `GET /api/admins/roles`, `PATCH /api/admins/roles/{name}` | 2.3 |
| Health and licence | `GET /healthz`, `GET /api/licensing/status` | 2.2 |
| Outside the backend | `https://ya.ru/favicon.ico` (internet probe), `api.telegram.org`, GitHub Releases, Google Fonts, printer TCP 9100, the POS's own LAN ports `:8765` (ws), `:8766` (udp), `:8770` (http), `:8771` (http) | 2.2, 2.4 |

### 2.1 Cashier flow (renderer)

| Method | Path (params) | Request fields | Response fields used | File:line | Purpose | Frequency |
|---|---|---|---|---|---|---|
| GET | `/cashiers` | — (public, no auth) | `data.cashiers[].{id, first_name, last_name, email, role, on_shift}` (`is_manager`, `permissions` typed but unused) | `src/pages/IndexPage.vue:230` | Login staff picker | On login-screen mount (each reload) |
| POST | `/auth-login` | `{user_id}` or `{email}`, `password: Number(pin)` | `data.token`, `data.user` (stored whole as `auth_user`: id, email, first_name, last_name, role, status, permissions?) | `src/pages/PinPage.vue:227` | PIN login | On 4th digit |
| GET | `/payment-methods` (VS) | — | `data.methods[].{code, label, icon (SVG HTML), color, sort_order, is_active}` | `src/composables/usePaymentMethods.ts:89` | Payment catalog → kv cache | Once per login (`PinPage.vue:242`) |
| GET | `/products` (VS) `?per_page=100&page=1..50` | — | `data.products[].{id, is_instant}` | `src/composables/useInstantProducts.ts:36` | Build the "instant product" id set (no auto-print) | Once per login, sequential pages until <100 rows (`PinPage.vue:246`) |
| GET | `/shifts/current` (VS) | — | `data.id` or `data.shift.id` (open check); `data.{id, total_orders}` (`start_time`, `total_revenue`, `cash_collected`, `expected_by_method` typed, unused) | `src/composables/useShift.ts:16`, `:51` | Is a shift open / shift summary | Login; ShiftCloseDialog open (`ShiftCloseDialog.vue:109`); Expenses init (`ExpensesPage.vue:273`) |
| POST | `/shifts/start` (VS) | `{}` | none (status ignored) | `src/composables/useShift.ts:20` | Open the cashier's shift | At login, if none is open |
| POST | `/shifts/end` (VS) | `{counted:{<method code>: int}, notes: ''}` | status 200/201; else `data.message` / `data.error` | `src/composables/useShift.ts:79` (also dead `endShift()` `:30` with `{}`) | Close shift with blind per-method count | "Smenani yakunlash" confirm |
| POST | `/auth-logout` | — | none (errors ignored) | `src/components/LogOutButton.vue:71` | Server-side logout | On logout |
| GET | `/orders` `?payment_status=UNPAID` or `?statuses=<PREPARING\|''\|CANCELLED>`, `&per_page=100` | — | `data.orders[].{id, display_id, order_type, status, total_amount, items (length only), items_count, created_at, description, delivery_address, phone_number, is_paid}` | `src/pages/OrdersPage.vue:468` | Orders board | Mount, filter change, every 3 s (paused while a dialog is open), on every SSE event, after pay/cancel/type/courier change |
| GET | `/orders/{id}` | — | `data.order` or `data`: above + `items[].{product.id, product.name, price, quantity}` (item `description` ignored), `user`/`cashier` `{id,name}`, `courier_assignment.{pk,name,phone,step}`, `delivery_person.{id,name,phone}` | `src/pages/OrdersPage.vue:484` | Row detail for the dialogs | Row tap |
| PATCH | `/orders/{id}/type` | `{order_type: HALL\|DELIVERY\|PICKUP}` | none | `src/pages/OrdersPage.vue:407`; `src/components/PaymentConfirmationDialog.vue:513`; `src/components/OrderInfoDialog.vue:302` | Change order type | On pick |
| GET | `/categories` `?status=ACTIVE&per_page=100` | — | `data.categories[].{id, name, colors[0]}` | `src/pages/CreateOrderPage.vue:466` | Category chips | Create-order mount |
| GET | `/products` `?per_page=100&page=N[&search=q \| &category_ids=id]` | — | `data.products[].{id, name, price, colors[0]}`, `data.pagination.has_next` | `src/pages/CreateOrderPage.vue:583` | Product grid | Each new view (search debounced 220 ms), "Ko'proq ko'rsatish"; memoised per page visit |
| POST | `/orders/create` | `{order_type, items:[{product_id, quantity, detail}], phone_number?, delivery_address?, order_note?, description? (legacy "address — note"), customer?:{name?, phone}}` | `data.order_id`, `data.display_id` | `src/pages/CreateOrderPage.vue:744` | Create order | "Saqlash" |
| GET | `/clients/lookup` (VS) `?phone=998XXXXXXXXX` | — | `data.client.{id,name}`, `data.stats.{order_count,last_order_at}`, `data.orders[].{order_type, delivery_address\|address, description}` | `src/components/OrderDetailsDialog.vue:288` | Returning customer + previous addresses | 200 ms after the 9th phone digit, on panel open with a full phone, on call quick-fill |
| POST | `/orders/{id}/apply-discount` (VS) | `{code}` | status 200 and `data.success !== false`; else `data.message` | `src/components/PaymentConfirmationDialog.vue:759` | Promo code | "Qo'llash" |
| GET | `/orders/{id}` (VS) | — | `data.order.total_amount` (or `data.total_amount`) | `src/components/PaymentConfirmationDialog.vue:768` | Re-read total after a promo | After a successful promo |
| POST | `/orders/{id}/remove-discount` (VS) | `{}` | none (always resets UI) | `src/components/PaymentConfirmationDialog.vue:787` | Remove promo | Promo "×" |
| POST | `/orders/{id}/pay` | header `Idempotency-Key: smart-pos-pay:<id>:<uuid>`; body `{payments:[{method, amount}], discount_percent, payment_method}` | status only (`response.status` on error decides retain/clear) | `src/components/PaymentConfirmationDialog.vue:936` | Take payment (split/mixed) | "To'landi" |
| POST | `/orders/{id}/cancel` | — | none | `src/components/PaymentConfirmationDialog.vue:994` | Cancel order (MANAGER/ADMIN) | "Bekor qilish" + confirm |
| GET | `/api/couriers/` (VS) | — | `data[].{pk, name, phone}` | `src/composables/useCouriers.ts:58` | Courier list (new delivery API) | First courier picker open / delivery dialog open, then cached for the app session |
| GET | `/couriers` (VS) | — | `data.items[].{id, name, phone}` | `src/composables/useCouriers.ts:71` | Legacy courier list fallback | When `/api/couriers/` is not 2xx |
| POST | `/api/couriers/assign` (VS) | `{order_id, courier_id\|null, addr_text}` | status 200/201 | `src/composables/useCouriers.ts:99` | Assign/clear courier (new API) | Courier pick |
| POST | `/orders/{id}/courier` (VS) | `{delivery_person_id\|null}` | status 200/201 | `src/composables/useCouriers.ts:106` | Assign/clear legacy delivery person | Courier pick (legacy) |
| POST | `/orders/print-jobs/claim` | — | `data.success`, `data.job.{claim_token, order.{display_id, order_type, order_origin, cashier.name\|user.name, items[].{product.name, quantity, price}, total_amount, description, delivery_address, phone_number}}` | `src/composables/useTelegramReceiptPrintJobs.ts:89` | Lease a Telegram-order receipt to print | Immediately, then every 5 s while OrdersPage is mounted and no dialog is open; 15 s back-off after a failure |
| POST | `/orders/print-jobs/{claim_token}/ack` | — | none | `src/composables/useTelegramReceiptPrintJobs.ts:84`, `:128` | Confirm printed (ack-only retry if it failed) | After a successful print |
| POST | `/orders/print-jobs/{claim_token}/fail` | `{error}` (≤500 chars) | none | `src/composables/useTelegramReceiptPrintJobs.ts:63` | Release job back to queue | Printer failure / non-TELEGRAM origin |
| GET | `/api/cashbox/shifts/{shiftId}/expenses/` | — | `data[].{id, amount, comment, category, recipient_user, recipient_supplier, created_at}` | `src/pages/ExpensesPage.vue:292` | Shift expense list | Page init, after save |
| GET | `/api/cashbox/categories/` (VS) | — | `data[].{id, name, sort_order}` | `src/pages/ExpensesPage.vue:324` | Expense categories | Opening the add form / category field |
| POST | `/api/cashbox/categories/` (VS) | `{name, sort_order}` | `data.{id, name, sort_order}` (or top level), `data.message` | `src/pages/ExpensesPage.vue:374` | Create expense category inline | "Qo'shish" |
| GET | `/api/cashbox/recipients/search/` (VS) `?q=` | — | `data.users[].{id, name, role}`, `data.suppliers[].{id, name, balance}` | `src/pages/ExpensesPage.vue:441` | Recipient search (staff + suppliers) | Field open, typing (250 ms debounce), clear |
| POST | `/api/cashbox/shifts/{shiftId}/expenses/` (VS) | `{amount, comment, category_id, recipient_user_id \| recipient_supplier_id}` | status; `data.message` / `data.errors.amount` | `src/pages/ExpensesPage.vue:533` | Record a cash expense | "Saqlash" |

Notes:
- Two different calls hit `GET /products`: the per-view grid (`CreateOrderPage.vue:583`) and the login-time instant scan (`useInstantProducts.ts:36`).
- Client lookup is implemented twice: here and in the operator store's `LOOKUP_ENDPOINT` (`src/stores/operator.ts:438`, §2.2).
- Backend capabilities documented in `BACKEND_TODO.md` but **not called anywhere in the UI**: `POST|PATCH /orders/{id}/details` (edit phone/description/courier after creation), add-item to an existing order, unpay/refund.

### 2.2 KDS, customer display, order stream, caller lookup, health, licence and update gate (renderer)

| Method | Path (params) | Request fields | Response fields used | File:line | Purpose | Frequency |
|---|---|---|---|---|---|---|
| GET | `/orders?statuses=PREPARING\|READY&per_page=100&page=N` (loops all pages) | — | envelope `success`; `data.orders[]`: `id, display_id, order_type, status, created_at, ready_at, cashier.name, user.email?, customer.telegram_id?, source/order_source/channel/origin?, items[]{id, product__id\|product.id, product__name\|product.name, product.is_instant, is_instant, quantity, detail, ready_at, is_ready}`; `data.pagination.has_next\|total_pages` | `src/composables/useKdsOrders.ts:91-93` | KDS board | mount, every 3 s, every SSE event, after each item/order action, tab switch, retry |
| GET | `/orders/{id}` | — | `data.order.user.email` (matches `tg-…@telegram.local`) | `src/pages/KDSPage.vue:274` | mark Telegram-bot tickets | once per ticket without cashier, per page session |
| GET | `/products/{id}` | — | `data.product.is_instant` | `src/composables/useKdsOrders.ts:162` | skip instant items when reopening | on reopen/undo, cached per product per session |
| POST | `/orders/{id}/items/{itemId}/ready` | no body | `data.items_status[]`, `data.order{status, ready_at}`, `data.item{id, ready_at}`, `data.order_status\|status`, `data.ready_at` | `src/composables/useKdsOrders.ts:262` | mark one line ready | on tap / double-click |
| POST | `/orders/{id}/items/{itemId}/unready` | no body | `data.item_id`, `data.order_status`, `items_status[]` | `src/composables/useKdsOrders.ts:262`, `:294` | undo one line; reopen loop | on tap; on "← JARAYONDA" |
| POST | `/orders/{id}/ready` | no body | `data.order.status`, `data.order.ready_at` / `data.ready_at` | `src/composables/useKdsOrders.ts:271` | whole order ready | on "TAYYOR" |
| PATCH | `/orders/{id}/status` | `{status:'PREPARING'}` | `data.order…` | `src/composables/useKdsOrders.ts:298` | legacy reopen when no line is ready | on "← JARAYONDA" |
| GET | `/orders/client-display` (`validateStatus: all`) | — | HTTP status (200 / 401 / 403); `data.processing[]{id, display_id}`, `data.finished[]{id, display_id}` (`total_amount?` typed, unused) | `src/pages/ClientDisplayPage.vue:418` | customer board | mount, every 3 s, every SSE event |
| SSE | `/orders/stream?token=<bearer>` | token in query string | named events `order.created`, `order.updated`, `order.status_changed`, `order.paid`, `order.cancelled`; JSON payload parsed but ignored by every consumer | `src/composables/useOrderStream.ts:51-57`, `:99`, `:111-123` | refresh trigger | one EventSource per mounted page (OrdersPage, KDSPage, ClientDisplayPage); reconnect 2 s doubling to 30 s; 2 s retry loop while logged out |
| GET | `/healthz` (timeout 4 s, `validateStatus: all`) | — | status code only | `src/composables/useNetworkStatus.ts:87` | backend reachability | every 8 s per window + online/offline/visibility + manual refresh |
| GET (fetch, no-cors) | `https://ya.ru/favicon.ico?_=<ts>` (external) | — | none (opaque) | `src/composables/useNetworkStatus.ts:64`, `:124` | internet reachability | every 30 s per window + events + manual |
| GET | `/api/licensing/status` (timeout 4 s) | — | `success`, `data{status, expires_at, last_heartbeat_at, grace_until, message, is_blocked, reason, balance, days_remaining, warn}` | `src/composables/useLicenseStatus.ts:76` | license gate and banner | every 30 s per window + after any license 503 + "Qayta tekshirish" |
| (any) | any endpoint answering 503 `code: license_*` | — | `code, status, message, banner, tenant{org_name, email}` | `src/boot/axios.ts:131-139` -> `useLicenseStatus.ts:107-119` | instant block | on refusal |
| GET | `/clients/lookup?phone=<+998…>` (`validateStatus: all`) | — | 404 = no customer; `data.client{id, name, phone, is_staff}`, `data.orders[]{id, display_id, status, is_paid, total_amount}` | `src/stores/operator.ts:438` | caller identity + open orders | per new operator-role call; 5 min cache per number |
| GET | `/cashiers` | — | `data.cashiers[]{id, name, is_manager, role}` | `src/pages/UpdatePage.vue:227` | manager list for the update gate | on UpdatePage mount |
| POST | `/auth-login` | `{user_id, password: +pin}` (number) | `data.user.role` (token discarded) | `src/pages/UpdatePage.vue:276-279` | verify manager PIN | on "Davom etish" |
| GET | `http://<ip>:8000/auth-me` (bare axios, timeout 4 s) | — | none (any response = OK) | `src/components/NetworkDiagnostics.vue:402` | test IP, only outside Electron (browser dev) | on "Tekshirish" |

### 2.3 Settings (renderer)

| Method | Path (params) | Request fields | Response fields used | File:line | Purpose | Frequency |
|---|---|---|---|---|---|---|
| GET | `/api/admins/categories` (`per_page=100`) | — | `data.categories[]`: `id, name, sort_order, colors[0], status`. Sorted by `sort_order` on the client | `src/pages/settings/CategoriesSettings.vue:264-267` | Category grid | On mount; after create, update or delete; after a failed reorder |
| POST | `/api/admins/categories` | `name`, `colors: [hex or '']`, `sort_order` (current max + 1) | none (toast only) | `CategoriesSettings.vue:331-334` | Create category | On Save |
| PUT | `/api/admins/categories/{id}` | `name`, `colors: [hex or '']` | none | `CategoriesSettings.vue:326` | Update category | On Save |
| DELETE | `/api/admins/categories/{id}` | — | none | `CategoriesSettings.vue:359` | Delete category | On confirm |
| POST | `/api/admins/categories/reorder` | `orders: [{id, sort_order}]` (every loaded category) | none | `CategoriesSettings.vue:393-398` | Persist drag order | On **every** drag end, even with no change |
| GET | `/api/admins/products` (`per_page=500`) | — | `data.products[]`: `id, name, price` (string), `colors[0], category.id`. `pagination.total_products` is typed but unused | `src/pages/settings/ProductsSettings.vue:333-336` | Product grid | On mount; after save or delete |
| GET | `/api/admins/categories` (`per_page=100`) | — | `data.categories[]`: `id, name, colors[0]` | `ProductsSettings.vue:346-349` | Filter tabs and category picker | On mount |
| POST | `/api/admins/products` | `name`, `price` (int), `category_id`, `colors: [] or [hex]` | on error: `response.data.message` | `ProductsSettings.vue:409-426` | Create product | On Save |
| PUT | `/api/admins/products/{id}` | same as POST | on error: `response.data.message` | `ProductsSettings.vue:423` | Update product | On Save |
| DELETE | `/api/admins/products/{id}` | — | none | `ProductsSettings.vue:453` | Delete product | On confirm |
| GET | `/api/admins/users` (`per_page=100`) | — | `data.users[]`: `id, first_name, last_name, email, role`. A 404 switches to the "not available" banner. `pagination` unused | `src/pages/settings/UsersSettings.vue:486-496` | User grid | On mount; after save or delete |
| POST | `/api/admins/users` | `first_name`, `last_name`, `role`, `email` (MANAGER only), `password` (4-digit PIN) | `data.user.email` or `user.email`, `branch_id` (for the login QR); on error `data.message` | `UsersSettings.vue:552-588` | Create user | On Save |
| PATCH | `/api/admins/users/{id}` | same; `password` only if a new 4-digit PIN was typed | on error `data.message` | `UsersSettings.vue:577` | Update user | On Save |
| DELETE | `/api/admins/users/{id}` | — | none | `UsersSettings.vue:618` | Delete user | On confirm |
| GET | `/api/admins/permissions` | — | `data.permissions[]`: `key, label, group`. A 404 shows the banner | `src/pages/settings/RolesSettings.vue:195` | Permission catalogue | On mount, in parallel with roles |
| GET | `/api/admins/roles` | — | `data.roles[]`: `name, permissions[]` | `RolesSettings.vue:196` | Role tabs | On mount |
| PATCH | `/api/admins/roles/{name}` | `permissions: string[]` | `data: {name, permissions}` (replaces the local copy) | `RolesSettings.vue:230-237` | Save a role's permissions | On Save |
| GET | `/api/couriers/` (any status accepted); if not 2xx with an array, falls back to GET `/couriers` | — | new API: `data[]` with `pk, name, phone`; legacy: `data.items[]` | `src/composables/useCouriers.ts:55-77`, called from `src/pages/settings/CourierQrSettings.vue:226-228` and `:188` | Existing-courier list (only `courier-api` entries are shown) | On mount; after a create |
| POST | `/api/couriers/create` | `first_name`, `last_name?`, `phone` (`+998` plus 9 digits) | `success, message, data.{id, phone, expires_at, courier.{name, phone}, qr.{v, type, server, token, expires_at}}` | `CourierQrSettings.vue:178-187` | Create courier and one-time login QR | On button press |
| POST | `/api/couriers/{id}/regenerate` | `{}` | same as create | `CourierQrSettings.vue:204-215` | New one-time QR for an existing courier | On tapping a courier |

The Receipt, Printer, Display, Order types, Promo code, Backup and Telegram pages make **no backend HTTP calls**. They use IPC (section 3).

HTTP made indirectly by settings writes, from the main process:
- Every **global** tweak change on a secondary PC is a POST to `http://<main IP>:8770/settings` with `{key, value, scope}`, 4 s timeout (`src-electron/tweaks-handler.ts:160-193,211-228`).
- Secondary PCs also GET that URL every 30 s (`tweaks-handler.ts:195-209,308-311`).
- Telegram actions run in the main-process reporting service (§3.6).

### 2.4 Main process: backend, LAN peers, Telegram, printers, updates

Main-process backend calls use Node/Undici `fetch` (not Electron `net`, so no system proxy) with a 10 s abort (`reporting-service.ts:175-201`), base URL `http://<configured host>:8000` (`device-role.ts:20-24`; on the main PC that is loopback). Headers on every Django call: `Authorization: Bearer <kv auth_token>`, `User-Agent: <main window UA>` (Django binds sessions to the UA, `electron-main.ts:360-367`), `Accept: application/json`.

| Method | Path (params) | Request fields | Response fields used | File:line | Purpose | Frequency |
|---|---|---|---|---|---|---|
| GET | `/auth-me` | headers only | `data.status`, `data.role`, `data.permissions[]` | `reporting-service.ts:617-640`; check `report-access.ts:16-44` | manager gate (ADMIN/MANAGER/`*`/`telegram.manage`) for every Telegram-settings IPC | per privileged `reports:*` IPC, cached 30 s per token; the settings page polls status every 5 s, so ≈2/min while it is open |
| GET | `/orders?per_page=100&page=<n>&order_by=-updated_at` (incremental) or `order_by=-created_at` (full) | headers only | `data.orders[].id/updated_at/created_at`; `data.pagination.has_next` or `current_page`+`total_pages` | `reporting-service.ts:808-821`; `backend-order-mapper.ts:247-270` | change detection for the local sales archive | main PC: at start, every 10 min, after each login, before every Telegram owner command, before the daily report, "refresh now"; pages until the watermark / start-of-window boundary |
| GET | `/orders/<id>` | headers only | `data` (or `data.order`/`order`): `id, display_id, order_number, created_at, updated_at, paid_at, status, is_paid, total_amount, cashier or payment_cashier{id,name,first_name,last_name}, user or creator or created_by{…}, order_type, items_count, items[]{id, product{id,name,category}, product__id, product__name, product__category__name, quantity, price or unit_price, line_total or total_amount or subtotal}, payments[]{method or payment_method, amount}, payment_method` | reconcile `reporting-service.ts:822-830` (8 in parallel); outbox/relay `:703-724`; mapper `backend-order-mapper.ts:172-245` | authoritative order snapshot for reports | per new/changed order during reconcile; per create/pay/cancel capture (outbox, 2 s tick); per relayed request from a secondary |
| POST | `http://<main-ip>:8771/v1/orders/<id>/refresh` (main PC's Electron, not Django) | headers only, no body | HTTP status only | client `reporting-service.ts:689-701`; server `:726-737, 752-786` | secondary till asks the main PC to refresh one order | per capture on a secondary; outbox backoff 2 s -> 5 min, forever |
| GET | `http://<main-ip>:8770/settings` (main PC's Electron) | none | `{version, scopes, values}` | `tweaks-handler.ts:195-209` | pull global tweaks | secondary PCs: at start + every 30 s |
| POST | `http://<main-ip>:8770/settings` | JSON `{key, value?, scope?}` | `{version, scopes, values}` | `tweaks-handler.ts:211-228` | push one global tweak | on each global tweak change made on a secondary |
| POST | `https://api.telegram.org/bot<token>/getMe`, `setMyName`, `setMyDescription`, `setMyShortDescription`, `setMyCommands` | JSON | `getMe`: `id, first_name, username, is_bot` | `telegram-report-bot.ts:238-265` | validate + brand the owner's bot | on "connect bot" |
| POST | `…/setMyProfilePhoto` | multipart `photo={"type":"static","photo":"attach://avatar"}`, `avatar=<jpg>` | `ok` | `telegram-api.ts:117-139` | bot avatar | on "connect bot" |
| POST | `…/setMyCommands` (chat scope) / `…/deleteMyCommands` | JSON `{commands, scope:{type:'chat', chat_id}}` | `ok` | `telegram-report-bot.ts:336-353` | owner command menu | on pair / unpair / reconnect |
| POST | `…/getUpdates` | `{offset, timeout: 25, allowed_updates: ['message','callback_query']}` | `update_id`, `message{chat{id,type}, from{id,first_name,last_name,username}, text}`, `callback_query{id, from, data, message}` | `telegram-report-bot.ts:367-407` | owner commands / pairing | continuous long poll on the main PC while a token is configured |
| POST | `…/sendMessage`, `…/answerCallbackQuery` | `{chat_id, text, parse_mode:'HTML', disable_web_page_preview, reply_markup?}` | `ok` | `telegram-report-bot.ts:845-861, 521-531` | reports, refusals, pagination | per command / daily report |
| POST | `…/sendDocument` | multipart `chat_id, caption, document=<csv>` | `ok` | `telegram-api.ts:141-161` | `/export` CSV, response-time CSV | on demand |
| TCP | `<printer ip>:<port>` (default `192.168.123.100:9100`) | ESC/POS bytes | none | `thermal-printer.ts:96-115` | network receipt printing | per print |
| GET | GitHub Releases of `otabek-2702/smart-pos-releases` (`latest.yml`, installer) | electron-updater | version, release notes, sha512 | `update-handler.ts:96-108, 120-131` | auto-update | +8 s after start, every 6 h, download on demand |
| GET | `https://fonts.googleapis.com/css2?family=Manrope…` (+ gstatic) | — | font | `receipt-template.ts:360-362` | receipt font | every print (offscreen windows) |
| TCP | renderer-supplied `host:port` | connect only | open / closed | `system-handler.ts:115-175` | backend discovery / probe | on demand (diagnostics) |

Inbound listeners opened by the main process (all bound to `0.0.0.0`): WebSocket `8765` and UDP `8766` (operator link, when enabled, any PC), HTTP `8770` (global tweaks, main PC), HTTP `8771` (report refresh relay, main PC).

## 3. Native (Electron main) capabilities

Everything in this section lives in `src-electron/`. Section 3.10 lists what a non-Electron rewrite has to replace.

### 3.0 Process / module map

| Module | Registered from | What it owns |
|---|---|---|
| `src-electron/electron-main.ts` | entry | single-instance lock, main kiosk window, client-display window, client-display IPC, display hot-plug, reporting service start/stop |
| `src-electron/electron-preload.ts` | both windows | the only renderer bridge: `window.electron` (`kv`, `system`, `settings`, `clientDisplay`, `printer`, `updater`, `reports`), `window.tweaks`, `window.operator`, `window.backend` |
| `src-electron/kv-store.ts` | `registerKvHandlers()` (`electron-main.ts:321`) | electron-store `kv-store.json` (renderer key/value store) |
| `src-electron/settings-handler.ts` | `registerSettingsHandler()` (`electron-main.ts:319`) | `app-settings.json` (receipt / printer / display) |
| `src-electron/print-handler.ts` (+ `receipt-template.ts`, `html-to-image.ts`, `thermal-printer.ts`) | `registerPrintHandler()` (`electron-main.ts:320`) | receipt rendering and printing |
| `src-electron/system-handler.ts` | `registerSystemHandler()` (`electron-main.ts:322`) | OS settings deep links, local IPs, TCP probe, /24 LAN scan |
| `src-electron/update-handler.ts` | `registerUpdateHandler()` (`electron-main.ts:323`) | electron-updater (GitHub Releases) |
| `src-electron/operator-handler.ts` (+ `operator-protocol.ts`, `operator-call-archive.ts`) | `registerOperatorHandler()` (`electron-main.ts:324`) | phone link: WebSocket :8765, UDP discovery :8766, call archive |
| `src-electron/tweaks-handler.ts` | `registerTweaksHandler()` (`electron-main.ts:325`) | scoped "tweaks" store + main-PC LAN HTTP server :8770 |
| `src-electron/reporting/*` | `new ReportingService(...)`, `registerReportingHandlers()` (`electron-main.ts:356-375`) | local SQLite sales archive, durable refresh outbox, LAN relay :8771, Telegram owner bot, backend response-time log |
| `src-electron/device-role.ts` | used by tweaks + reporting | "main PC" = configured backend host is loopback (`device-role.ts:9-18`); default host `127.0.0.1` (`:13`) |
| `src-electron/persist-path.ts` | used by every store | `%PROGRAMDATA%\AlphaPOS` (machine-wide, survives uninstall), falls back to Electron `userData` (`persist-path.ts:17-29`) |

There is no embedded backend: the Django launcher is commented out (`electron-main.ts:5, 23, 155-183, 349`).

### 3.1 IPC inventory

57 `ipcMain.handle` channels, 7 main→renderer push events, and 2 preload listeners (`backend-error`, `backend-log`) that nothing ever sends. No `ipcMain.on` is used. The preload has no generic `invoke(anyChannel)` passthrough (`electron-preload.ts:34-39`), so a handler that is not wired in the preload cannot be reached from the renderer.

| Channel | Kind | Handler file:line | Args -> return | Native behaviour | Renderer caller(s) |
|---|---|---|---|---|---|
| `kv:get` | handle | `kv-store.ts:82` | `(key)` -> value or `null` | electron-store read | `src/utils/storage.ts:106` (`readPersistent`) |
| `kv:set` | handle | `kv-store.ts:86` | `(key, value)` -> `true` | writes, notifies in-process listeners (reporting role/token watcher), then broadcasts the WHOLE store to every window | `storage.ts:60` (one-shot localStorage migration), `storage.ts:130` (`write`) |
| `kv:delete` | handle | `kv-store.ts:93` | `(key)` -> `true` | delete + notify + full broadcast | `storage.ts:145` (`remove`) |
| `kv:clear` | handle | `kv-store.ts:100` | `()` -> `true` | wipes the whole store | none (exposed in preload `:49`, never called) |
| `kv:getAll` | handle | `kv-store.ts:108` | `()` -> whole store (includes `auth_token`) | boot hydration of the renderer hot cache | `storage.ts:33` |
| `kv:changed` | send -> all windows | `kv-store.ts:69` | full store object | live cross-window cache sync | `storage.ts:39`; `useCategoryLayout.ts:22-24`, `useDiscountPolicy.ts:31-33`, `useOrderTypes.ts:42-44`, `usePaymentMethods.ts:75-77`, `usePaymentPrefs.ts:40-42` |
| `system:openWifi` | handle | `system-handler.ts:181` (fn `:15-34`) | `()` -> `{success, error?}` | Windows: `shell.openExternal('ms-availablenetworks:')` (Wi-Fi flyout); macOS: `exec('open …Network.prefPane')`; Linux: `exec('gnome-control-center wifi')` | `src/pages/IndexPage.vue:40` |
| `system:openNetwork` | handle | `system-handler.ts:182` (fn `:36-52`) | `()` -> `{success}` | Windows `ms-settings:network-status` | none |
| `system:openPrinters` | handle | `system-handler.ts:183` (fn `:54-69`) | `()` -> `{success}` | Windows `ms-settings:printers` | none |
| `system:getLocalIps` | handle | `system-handler.ts:187` (fn `:88-108`) | `()` -> `[{address, subnet, iface}]` | non-internal IPv4s, skips `169.254.*`; `subnet` = first three octets (assumes /24) | `src/components/NetworkDiagnostics.vue:450`; `src/pages/settings/UsersSettings.vue:379-382` (QR `server` field) |
| `system:probeTcp` | handle | `system-handler.ts:191` (fn `:115-136`) | `(host, port, timeoutMs)` -> `{ok, ms}` | raw TCP connect, timeout clamped 100-10000 ms | `NetworkDiagnostics.vue:392`, `IndexPage.vue:109` |
| `system:scanForServers` | handle | `system-handler.ts:201` (fn `:151-175`) | `(subnet, port)` -> `[{ip, ms}]` sorted by latency | probes `.1-.254`, 32 parallel workers, 800 ms timeout each; starting a scan cancels the previous one | `NetworkDiagnostics.vue:472` |
| `system:cancelScan` | handle | `system-handler.ts:216` | `()` -> `boolean` | flips the active scan token | `NetworkDiagnostics.vue:485` |
| `settings:get` | handle | `settings-handler.ts:180` | `()` -> AppSettings | read cache | none (not in preload: unreachable) |
| `settings:save` | handle | `settings-handler.ts:185` | `(AppSettings)` -> `{success}` | write `app-settings.json` | none (unreachable) |
| `settings:getReceipt` | handle | `settings-handler.ts:202` | `()` -> ReceiptSettings | | `src/pages/settings/ReceiptSettings.vue:397` |
| `settings:saveReceipt` | handle | `settings-handler.ts:207` | `(ReceiptSettings)` -> `{success, error?}` | replaces `receipt` section, rewrites `app-settings.json` | `ReceiptSettings.vue:407, 527` |
| `settings:getPrinter` | handle | `settings-handler.ts:229` | `()` -> PrinterSettings | | `src/pages/settings/PrinterSettings.vue:255` |
| `settings:savePrinter` | handle | `settings-handler.ts:234` | `(PrinterSettings)` -> `{success}` | replaces `printer` section | `PrinterSettings.vue:268, 288` |
| `settings:getDisplay` | handle | `settings-handler.ts:256` | `()` -> DisplaySettings | | `IndexPage.vue:135, 290, 308`; `src/pages/ClientDisplayPage.vue:297`; `src/pages/settings/DisplaySettings.vue:714` |
| `settings:saveDisplay` | handle | `settings-handler.ts:261` | `(DisplaySettings)` -> `{success}` | replaces `display`, broadcasts `display-settings-updated`, opens/closes the customer window when `clientDisplayEnabled` flips (`:278-283` -> `electron-main.ts:305-315`) | `IndexPage.vue:318`, `DisplaySettings.vue:724` |
| `settings:reset` | handle | `settings-handler.ts:294` | `()` -> `{success}` | writes defaults | none (unreachable) |
| `display-settings-updated` | send -> all windows | `settings-handler.ts:169` | DisplaySettings (incl. `logoBase64`) | live restyle of the customer display | `ClientDisplayPage.vue:313` |
| `client-display:open` | handle | `electron-main.ts:330` | `(forcePreview?)` -> `{success, mode}` | manual open; bypasses the auto-open toggle; focuses an existing window; preload sends no argument (`electron-preload.ts:87`) so `forcePreview` is always false | `DisplaySettings.vue:758` |
| `client-display:close` | handle | `electron-main.ts:336` | `()` -> `boolean` | closes customer window | none (not in preload: unreachable) |
| `client-display:status` | handle | `electron-main.ts:341` | `()` -> `{isOpen, mode: secondary/preview/none, hasSecondMonitor}` | | `DisplaySettings.vue:748` |
| `print-receipt` | handle | `print-handler.ts:239` | `(PrintReceiptData)` -> `{success, error?}` | picks logo, renders HTML, prints via Windows driver or raw ESC/POS (see 3.2) | `src/pages/CreateOrderPage.vue:521`; `src/components/PaymentConfirmationDialog.vue:869, 900`; `src/components/OrderInfoDialog.vue:253`; `src/composables/useTelegramReceiptPrintJobs.ts:101` |
| `print-test` | handle | `print-handler.ts:269` | `()` -> `{success, error?}` | prints a fixed sample DELIVERY receipt (with discount + free item) | `PrinterSettings.vue:289`, `ReceiptSettings.vue:530` |
| `printer:list` | handle | `print-handler.ts:312` | `()` -> `[{name, displayName, isDefault}]` | `webContents.getPrintersAsync()` on the first window | `PrinterSettings.vue:208` |
| `print-preview` | handle | `print-handler.ts:331` | `()` -> `{success, html}` | sample receipt HTML | none (not in preload: unreachable) |
| `print-test-save` | handle | `print-handler.ts:368` | `()` -> `{success, filePath}` | rasterises a sample receipt to `Desktop\receipt-test-<ts>.png` | none (unreachable) |
| `debug-logo-path` | handle | `print-handler.ts:415` | `()` -> `{found, path, searchedPaths}` | logo search debug; uses `__dirname` (`:425-426`) inside an ESM main bundle | none (unreachable) |
| `updater:get` | handle | `update-handler.ts:113` | `()` -> UpdateState | | `src/composables/useAppUpdate.ts:51` |
| `updater:check` | handle | `update-handler.ts:115` | `()` -> UpdateState | `autoUpdater.checkForUpdates()` (packaged only) | `useAppUpdate.ts:77` |
| `updater:download` | handle | `update-handler.ts:120` | `()` -> UpdateState | `autoUpdater.downloadUpdate()` | `useAppUpdate.ts:80` |
| `updater:install` | handle | `update-handler.ts:134` | `()` -> void | `autoUpdater.quitAndInstall(false, true)`: quits, runs the NSIS installer with its UI, relaunches | `useAppUpdate.ts:83` |
| `updater:state` | send -> all windows | `update-handler.ts:45` | UpdateState `{status, currentVersion, version, releaseNotes, percent, error}` | progress / badge | `useAppUpdate.ts:49` |
| `reports:status` | handle | `reporting-service.ts:889` | `()` -> ReportingStatus | main-window sender only (`:882-887`); main PC only; manager check via `/auth-me` | `src/pages/settings/TelegramReportsSettings.vue:427, 487` (polled every 5 s, `:654`) |
| `reports:capture` | handle | `reporting-service.ts:893` | `(orderId, kind)` -> `true` | appends to the durable outbox, kicks processing | `CreateOrderPage.vue:756` (`created`); `PaymentConfirmationDialog.vue:950` (`paid`), `:996` (`cancelled`). Kind `updated` is never sent |
| `reports:connectTelegram` | handle | `reporting-service.ts:901` | `(botToken)` -> ReportingStatus | validates token with Telegram, renames bot, sets avatar, stores token encrypted | `TelegramReportsSettings.vue:522` |
| `reports:disconnectTelegram` | handle | `reporting-service.ts:908` | `()` -> ReportingStatus | drops token/owner | `TelegramReportsSettings.vue:537` |
| `reports:createPairing` | handle | `reporting-service.ts:912` | `()` -> `{url, expiresAt}` | one-time `https://t.me/<bot>?start=<token>` link, 10 min | `TelegramReportsSettings.vue:545` |
| `reports:unpair` | handle | `reporting-service.ts:916` | `()` -> ReportingStatus | removes owner + owner command menu | `TelegramReportsSettings.vue:572` |
| `reports:savePreferences` | handle | `reporting-service.ts:920` | `({dailyEnabled, dailyTime, performanceLoggingEnabled})` -> ReportingStatus | persists, then pushes `reports:performance-logging-changed` | `TelegramReportsSettings.vue:578` |
| `reports:performanceLoggingEnabled` | handle | `reporting-service.ts:933` | `()` -> boolean (always false on secondary PCs) | | `src/boot/axios.ts:35` |
| `reports:recordBackendTiming` | handle | `reporting-service.ts:937` | `({timestamp, method, url, status, durationMs, outcome})` -> boolean | appends one CSV row | `boot/axios.ts:56-65` (every API response while enabled) |
| `reports:sendBackendPerformanceStats` | handle | `reporting-service.ts:944` | `()` -> ReportingStatus | sends the CSV to the owner on Telegram | `TelegramReportsSettings.vue:606` |
| `reports:sendTest` | handle | `reporting-service.ts:948` | `()` -> `true` | refresh + "test" day summary to owner | `TelegramReportsSettings.vue:590` |
| `reports:refreshNow` | handle | `reporting-service.ts:953` | `()` -> ReportingStatus | 7-day reconcile from backend | `TelegramReportsSettings.vue:613` |
| `reports:performance-logging-changed` | send -> main window | `reporting-service.ts:926` | boolean | toggles axios timing hook | `boot/axios.ts:95` |
| `tweaks:get` | handle | `tweaks-handler.ts:244` | `()` -> `{local, global, isMainPc}` | | `src/composables/useTweaks.ts:55` |
| `tweaks:setLocal` | handle | `tweaks-handler.ts:246` | `(key, value)` -> `{local, global}` | writes `tweaks.local.json`, broadcasts | `useTweaks.ts:87, 102` |
| `tweaks:setGlobal` | handle | `tweaks-handler.ts:253` | `(key, value, scope?)` -> `{local, global, error?: 'main-unreachable'}` | main PC: write `tweaks.global.json`; secondary: HTTP POST to main PC :8770 | `useTweaks.ts:84, 99, 103` |
| `tweaks:export` | handle | `tweaks-handler.ts:271` | `()` -> `{ok, path?}` | native Save dialog, writes `{local, global}` JSON (`alphapos-sozlamalar.json`) | `useTweaks.ts:123` -> `src/pages/settings/BackupSettings.vue:71` |
| `tweaks:import` | handle | `tweaks-handler.ts:282` | `()` -> `{ok}` | native Open dialog, merges local; merges global only on the main PC | `useTweaks.ts:124` -> `BackupSettings.vue:84` |
| `tweaks:changed` | send -> all windows | `tweaks-handler.ts:97` | `{local, global}` | | `useTweaks.ts:54` |
| `operator:status` | handle | `operator-handler.ts:391` | `()` -> `{enabled, running, id, name, error}` | waits for the startup restore | `src/stores/operator.ts:188-189` |
| `operator:pairing` | handle | `operator-handler.ts:395` | `()` -> `{version: 2, id, name, url, discoveryPort}` | QR payload incl. the secret token | `stores/operator.ts:219` |
| `operator:customer-name` | handle | `operator-handler.ts:396` | `(phone, name)` -> void | saves name in archive, pushes `customer_name` to all phones | `stores/operator.ts:418, 515` |
| `operator:order-created` | handle | `operator-handler.ts:399` | `(phone, orderId)` -> boolean | validates, pushes `order_created` to all phones | `stores/operator.ts:509` |
| `operator:start` | handle | `operator-handler.ts:402` | `()` -> status + pairing | persists `enabled=true`, binds WS + UDP | `stores/operator.ts:205` |
| `operator:stop` | handle | `operator-handler.ts:407` | `()` -> status | persists `enabled=false`, closes sockets | `stores/operator.ts:205` |
| `operator:state` | send -> main window | `operator-handler.ts:204` | OperatorStatus | | `stores/operator.ts:186` |
| `operator:call-event` | send -> main window | `operator-handler.ts:132` | `call_start / call_end / phone_role / call_state / phone_gone` | | `stores/operator.ts:185` |
| `backend-error` | preload listener only | `electron-preload.ts:188-189` | string | NOTHING in main sends it | `src/boot/backend-listener.ts:7` (dead) |
| `backend-log` | preload listener only | `electron-preload.ts:191-192` | string | NOTHING in main sends it | `backend-listener.ts:17` (dead) |

Cross-check results:
- Handlers with no preload exposure (unreachable, dead): `client-display:close`, `settings:get`, `settings:save`, `settings:reset`, `print-preview`, `print-test-save`, `debug-logo-path` (7).
- Preload functions no renderer code calls: `electron.kv.clear`, `electron.system.openNetwork`, `electron.system.openPrinters`; `backend.onError/onLog` are called but can never fire.
- Every other preload function has a handler and at least one caller.
- Only `reports:*` validates the sender (main window only). Every other channel is callable from both windows (the customer display loads the same preload, `electron-main.ts:99`).

### 3.2 Receipt printing

There is ONE receipt template and ONE configured printer per PC. There are no kitchen tickets, no category/station routing, no multiple printers, no copies setting, no cash-drawer kick (grep for drawer / `ESC p` / `0x70` finds nothing). Kitchen work goes through the KDS screen instead. When to print (before/after payment per order type, skip all-"instant" orders) is decided in the renderer (`src/composables/usePrintPolicy.ts`, tweak keys `print.<TYPE>.before/after`); main only prints what it is given.

**Payload accepted by `print-receipt`** (`print-handler.ts:108-121`, `receipt-template.ts:47-63`): `displayId`, `orderType` (`HALL`/`PICKUP`/`DELIVERY`/other), `cashierName`, `items[{name, quantity, price}]`, `total`, optional `description`, `phoneNumber`, `address`, `subtotal`, `discountPercent`, `freeItems[{name, promo}]`, `logoBase64`. No renderer caller sends `freeItems` or `logoBase64` (grep: only the commented-out logo code at `CreateOrderPage.vue:489-517`), so the "Bepul" (free promo item) block only appears on the test print. `ReceiptItem.description` exists in the type (`receipt-template.ts:19`) but is never rendered (`:272-281`), so per-item notes never print.

**Flow** (`print-handler.ts:239-267`):
1. Logo choice: custom `receipt.logoBase64` when `useDefaultLogo` is false; else the "default logo" from disk; else `data.logoBase64` (`:246-255`). The default logo is looked up by fixed file names (`logo-black-default.png`, `logo-default.png`, `logo-black.png`, `logo-black.jpg`, `logo.png`, `logo.jpg`) in dev `src/assets` and in `resources/assets`, `app.asar/assets`, `…/dist/assets` (`:36-65`), with ~24 synchronous `existsSync` checks and a `console.log` per candidate on every print (`:67-81`); a hit is read synchronously and base64-encoded (`:95-101`). Packaging never ships these files (see Defects), so in an installed build the default logo is most likely empty.
2. HTML: `generateReceiptHtml(data, logo, receiptSettings, {print: connectionType==='usb', sizes})` (`receipt-template.ts:235-397`). Content top to bottom: logo (full printable width), date `DD.MM.YYYY · HH:MM` + `Chek №<displayId> · <order-type label> · <cashier>`, delivery block (DELIVERY only: "Mijoz" phone formatted by `src/utils` `formatPhoneNumber`, "Manzil" address), item rows `name  qty×  line total`, free items with a "Bepul" badge, totals (`Oraliq summa` / `Chegirma N%` / `Jami … so'm`, breakdown only when `discountPercent>0 && subtotal!=null`), `Izoh` (description) and, for non-delivery orders, `Mijoz tel`, optional QR image + caption + handle, a large "BUYURTMA RAQAMI" order number, and a footer (thank-you line, "feedback phone" title + number, multi-line extra text). Order-type labels come from kv key `pos:orderTypeLabels` merged over `{HALL:'Zal', PICKUP:'Olib ketish', DELIVERY:'Yetkazib berish'}` (`:67-78`).
3. Styling: all text black, only the divider is grey `#b0b5bb` so it halftones (`:105-110`). Two physical dimension sets: print mode = 72 mm body, 2 mm padding, base font `3.05 mm × fontScale`, logo 44×22 mm, QR 26 mm; raster mode = 576 px body, base `24 px × fontScale`, QR 200 px (`:119-137`). `fontScale` is clamped 0.8-1.4 (`:116`); per-part multipliers `receipt.size.{meta,delivery,items,total,grand,orderno,footer}` (0.6-2.0) come from the GLOBAL tweak store (`print-handler.ts:12-18`, `receipt-template.ts:118, 153-160, 225-233`). Font: Manrope loaded from Google Fonts over the internet (`receipt-template.ts:360-362`), falling back to "Hanken Grotesk" (not installed on Windows; it is bundled only in the renderer) and then Arial.
4. Transport (`print-handler.ts:212-227`), chosen by `printer.connectionType`:
   - **`usb`** (any Windows-installed printer, USB or driver): `printViaWindows` (`:132-208`) writes the HTML to `%TEMP%\smartpos-receipt-<ms>.html` (sync), opens a hidden `offscreen` BrowserWindow 400×800 (`:138-143`), loads the file, checks that the saved printer name still exists (`getPrintersAsync`, error text "Sozlangan printer topilmadi … Sozlamalar → Printer dan qayta tanlang", `:151-163`), waits for `document.fonts.ready`, every `<img>` decode and two animation frames (`:170-179`), measures `scrollHeight`, then `webContents.print({silent: true, printBackground: true, deviceName: name or '' (= OS default), pageSize: {width: 80 000 µm, height: px×25400/96 + 25 000 µm}, margins: none})` (`:184-199`). The extra 25 mm is trailing feed for the cutter. `success` from Electron means "spooled", not "printed". Window closed and temp file deleted in `finally` (`:200-207`).
   - **`network`** (default): `htmlToImage(html)` (`html-to-image.ts:8-58`) loads the HTML as a `data:` URL in a hidden offscreen 576×800 window, waits for fonts/images/2 frames, resizes to content height + 20 px, waits a fixed 200 ms, `capturePage()` -> PNG. `ThermalPrinter(ip, port).printImage` (`thermal-printer.ts:5-116`): Jimp decode, resize to 576 px wide, grayscale, hybrid 1-bit conversion (luma < 80 black, >= 225 white, 4×4 Bayer dither in between) via a per-pixel JS loop (`:38-52`), ESC/POS: `ESC @` init, `ESC a 1` centre, a single `GS v 0` raster block for the whole receipt, `ESC d 5` feed, `GS V 0` full cut (`:57-91`); one new TCP socket to `ip:port` (default `192.168.123.100:9100`, `settings-handler.ts:71-76`) with a 10 s timeout; resolves after the write callback (`:96-115`). No retry, no status read-back, no queue.
5. Errors: returned as `{success:false, error}`; callers mostly ignore them (`PaymentConfirmationDialog.vue:869, 900` use `void …printReceipt`; `CreateOrderPage.vue:521-528` and `OrderInfoDialog.vue:253-254` only `console.error`); the Telegram job poller releases the job back to the backend on failure (`useTelegramReceiptPrintJobs.ts:101-125`).

**Paper width**: only 80 mm paper / 72 mm (576-dot) print area exists (`print-handler.ts:133`, `receipt-template.ts:121, 130, 141`, `thermal-printer.ts:17`, `html-to-image.ts:10`). `docs/overview.md:115-116` claims 58/80 mm; there is no such setting in code.

**Printer selection**: `printer:list` returns Windows printers for the picker; the choice is saved as `printer.usbPrinterName` in the per-PC `app-settings.json`; `''` = OS default printer.

**`print-test`** (`print-handler.ts:269-309`): sample DELIVERY receipt #999 with three items, a free item "Souz BBQ · SMART10", 10 % discount, phone and address, printed through the same transport.

**Telegram receipt print jobs**: main has no special code for them. The renderer (`useTelegramReceiptPrintJobs.ts`, created at `OrdersPage.vue:545`, started in `onMounted` `:576`, stopped on unmount `:581`, paused while a dialog is open) polls `POST /orders/print-jobs/claim` every 5 s, maps the leased order to the normal `print-receipt` payload (cashier fallback "Telegram", no discount/free items), calls `print-receipt`, then `…/ack` or `…/fail` (`:63-128`). So Telegram/delivery-bot receipts print on whichever till currently shows the Orders page and claims the backend lease first, on that till's own printer; if no till is on the Orders page, nothing prints.

**Dev leftovers**: root `test-receipt.js` (Node script writing an HTML preview of an older table-layout receipt, labels "S soboy"/"Dostavka") and `receipt-preview.html` (static 576 px mock) are not used by the app.

### 3.3 Client (customer) display window

- Same `index.html` + same preload, routed to `#/client-display` (`electron-main.ts:143-149`). `webSecurity: false` like the main window (`:102`), `setWindowOpenHandler` deny (`:136`).
- Two modes (`electron-main.ts:86-152`):
  - **second monitor**: fullscreen `kiosk: true` window at the secondary display's bounds (`:124-133`). "Secondary" = the first display whose id differs from the primary (`:185-189`); with 3+ monitors there is no choice of which one.
  - **preview**: framed, resizable window, width min(1280, work-area − 100) at 16:9, min 800×450, title "Mijozlar displeyi (Ko'rish)" (`:106-122`); used when no second monitor exists (or `forcePreview`, which the renderer cannot pass).
- Auto-open: at startup and on every `display-added`/`display-removed` (`:281-299, 378-379`) if a second monitor exists, no customer window exists, and `display.clientDisplayEnabled` is true (default `true`, `settings-handler.ts:85`).
- Health check: every 5 min re-opens the second-monitor window if it vanished, never opens a preview or steals focus (`electron-main.ts:30, 200-227, 355`); stopped on `before-quit` (`:382-385`).
- Toggle: saving display settings with a changed `clientDisplayEnabled` immediately closes the window (off) or opens it on the second monitor (on) (`settings-handler.ts:278-283` -> `electron-main.ts:305-315`). A manual "open" from Settings works even when the toggle is off (`:229-235, 330-333`).
- Live restyle: `display-settings-updated` is sent to every window on each save (`settings-handler.ts:166-171`).
- Data: the customer window boots its own renderer, hydrates the kv cache (so it gets `auth_token` via `kv:changed` when the cashier logs in) and polls the backend itself; main does not relay order data to it.
- Monitor unplug: nothing closes or re-targets an existing customer window on `display-removed` (see Defects).

### 3.4 Kiosk / window behaviour

- Single instance: `app.requestSingleInstanceLock()`; a second launch focuses/restores the existing main window (`electron-main.ts:36-46`). Module-level handler registration (`:319-325`) and the `whenReady` block (`:348-380`) are outside the lock's else-branch.
- Main window: on the primary display, `fullscreen: true, kiosk: true`, `contextIsolation: true`, `webSecurity: false` (CORS bypass, comment `:61-69`), preload, icon (`:48-84`). `nodeIntegration`/`sandbox` left at Electron defaults. All `window.open` requests denied (`:75`). No `will-navigate` guard, no `Menu.setApplicationMenu`, DevTools not disabled, no `before-input-event` key filtering, no `globalShortcut` (grep of `src-electron/` finds none), so Electron's default menu accelerators stay active.
- Quit: `window-all-closed` -> `app.quit()` on Windows (`:387-391`); `before-quit` stops the customer-display health timer and the reporting service (`:382-385`) and shuts the operator sockets (`operator-handler.ts:411-413`).
- Not present: crash recovery (`render-process-gone`, `unresponsive`), `uncaughtException` handling, file logging (34 `console.*` calls only), auto-launch at Windows login (`setLoginItemSettings`), `powerSaveBlocker` (screens may sleep on KDS / customer display), hardware-acceleration switches (grep finds none).
- Dev vs prod: `process.env.DEV` -> `loadURL(APP_URL)`, else `loadFile('index.html')` (`:77-81`).

### 3.5 Operator phone link (CTI)

Purpose: an Android "operator" phone (separate app) streams live call information to the POS; the POS shows caller dialogs/banners and pushes customer names and "order created" notices back.

- **Transport**: `ws` WebSocketServer on `0.0.0.0:8765`, `maxPayload` 64 KiB, plain `ws://` (no TLS) (`operator-handler.ts:24, 253-267`). Runs on any PC where the operator mode is enabled (not tied to main/secondary role).
- **Auth**: `verifyClient` accepts only `?token=<token>` equal to the stored token (`:257-266`). Token = 32 random bytes hex, device id = random UUID, both created once and persisted with `enabled` in electron-store `operator-link.json` under `%PROGRAMDATA%\AlphaPOS` (`:73-86`). They never rotate (stop/restart/reboot/IP change keep them, `docs/operator-link.md:15-21`).
- **Pairing QR** (`operator:pairing`, `:99-107`; rendered in the renderer with `qrcode`, `stores/operator.ts:219-220`): `{"version":2,"id":"<uuid>","name":"<hostname>","url":"ws://<first non-internal IPv4>:8765?token=<token>","discoveryPort":8766}`. IP = first non-internal IPv4 of any adapter (`:33-40`).
- **UDP discovery** (`:315-369`): socket bound `0.0.0.0:8766`. No periodic beacon: the phone broadcasts `{"type":"operator_discover","id":"<uuid>","nonce":"<≤128 chars>"}`; only the machine with that id, while enabled and listening, unicasts back `{"type":"operator_discovered","id","nonce","port":8765}` (packets > 1 KiB ignored). The token is never sent over UDP.
- **Startup restore**: after `app.whenReady`, if `enabled` was saved, the server starts again, before any cashier login (`:213-218, 390`). Bind failure (port in use) -> `error` set, retry every 5 s (unref'd timer) while enabled (`:240-247, 304-311`). Start/stop calls are serialised through a promise queue (`:207-211`).
- **Phone → POS frames** (validated by `operator-protocol.ts`; any invalid entry drops the whole frame):
  - `operator_hello {protocol ≥3 ≤1000, role: 'operator'|'cashier', app?}` (`:88-104`) — no hello = protocol-2 operator phone.
  - `call_state {calls: ≤10 × {id, phone (≤40 chars, digits + dialling punctuation, empty = hidden), direction in/out, state ringing|active|waiting|ended, since (ms), customerName?}}` (`:46-73, 105-114`).
  - `call_start {phone ≤80, direction}`, `call_end {phone, record?}` (legacy protocol 2; ignored except the attached record once the socket said hello with protocol ≥3, `operator-handler.ts:181-199`).
  - `call_record {record}` where record = `{id ≤160, phone ≤80, direction, startedAt, endedAt|null ≥ startedAt, revision? ≥0 int, …any extra fields kept}` (`operator-call-archive.ts:36-58`).
- **POS → phone frames**: `customer_name {phone, name}` (after a renderer lookup via `operator:customer-name`, and automatically for cached numbers on `call_start` / once per listed call in `call_state`, `operator-handler.ts:109-113, 135-145, 186-189`); `call_record_ack {id, revision?}` only after the record is durably written (`:152-167`); `order_created {phone, orderId, at}` to every phone (`operator-protocol.ts:134-149`, `operator-handler.ts:116-121`).
- **Main → renderer** (`operator:call-event`, main window only): `phone_role {source, role}`, `call_state {source, role, calls}`, `call_start {source, phone, direction}`, `call_end {source, phone}`, `phone_gone {source}` on socket close (`operator-handler.ts:169-199, 278`). `source` = `p1`, `p2`, … per connection, so several phones can be connected at once. Messages are dropped when the mode is disabled (`:280`).
- **Call archive** (`operator-call-archive.ts`): one JSON file per call id at `AlphaPOS\operator-calls\records\<sha256(id)>.json`, temp-file + fsync + rename (`:10-25, 61-95`); a lower `revision` never overwrites a higher one (`:87-95`). `operator-calls\customer-names.json` maps phone digits -> last known name (`:97-107`). No reader, export, upload or retention exists for the records.
- **Heartbeat**: none (no ping/pong; a phone that leaves Wi-Fi stays "connected" until TCP gives up).
- **Firewall**: nothing in code opens Windows Firewall ports 8765/8766 (or 8770/8771); `docs/operator-link.md:56-60` leaves it to installation.

### 3.6 Telegram reporting service (`src-electron/reporting/*`)

What it is: a local sales archive on the MAIN PC plus a private Telegram bot for ONE owner. Secondary tills only queue "this order changed" events and forward them to the main PC.

- **Roles** (`reporting-service.ts:415-474`): on start, the main PC (backend host is loopback) opens SQLite, starts the 10-min reconcile timer, the LAN relay server on `0.0.0.0:8771`, the Telegram long-poll loop and an initial reconcile (7 days when there is no watermark, else incremental). Every PC runs the outbox processor every 2 s. A change of kv `pos:IpAdress` re-evaluates the role at runtime (`:422-426, 455-474`); an `auth_token` change triggers outbox processing and (main) a reconcile (`:426-430`).
- **Capture path**: renderer calls `reports:capture(orderId, kind)` after create / pay / cancel -> durable JSONL outbox `AlphaPOS\reporting\refresh-outbox.jsonl`, one pending entry per order id, fsync per append, compaction at ≥128 entries, backoff 2 s × 2^n capped at 5 min, retried forever (`report-outbox.ts:73, 89-98, 128-190`). Main PC: `GET /orders/<id>` -> map -> upsert (`reporting-service.ts:703-724`). Secondary: `POST http://<main-ip>:8771/v1/orders/<id>/refresh` with its own bearer token + User-Agent (`:689-701`); the main PC relays it to the backend with those headers (`:752-786`).
- **Reconcile** (`reconcileBackendOrders`, `reporting-service.ts:256-370`, `runReconcile` `:797-852`): list `GET /orders?per_page=100&page=N&order_by=-updated_at` (incremental, from saved watermark minus 5 min) or `order_by=-created_at` (full, back to `<from date>T02:00Z` = 07:00 Tashkent); list rows are only change hints; every new/changed id is fetched from `GET /orders/<id>` (8 at a time) and upserted; the watermark (`reporting\sync-state.json`) is committed only after all pages succeed; repeated/empty pages abort. Triggered: start, every 10 min, login, every Telegram command, scheduled daily report, "refresh now" (7 days).
- **Auth to the backend**: the CURRENT POS session's bearer token from kv `auth_token` (`:642-646`) and the main window's User-Agent (Django binds sessions to UA; `electron-main.ts:360-367`, `reporting-service.ts:648-661`). No login = no sync ("POS login is required to refresh reports").
- **Manager gate** for every settings IPC: `GET /auth-me`; allowed if `data.status` is empty or `ACTIVE` and role ADMIN/MANAGER or permissions contain `*` or `telegram.manage` (`report-access.ts:16-44`); cached 30 s per token digest (`reporting-service.ts:617-640`). IPC only from the main window (`:882-887`).
- **Order mapping** (`backend-order-mapper.ts:172-245`): keeps `id`, `display_id`, `order_number`, `created_at`, `updated_at`, `paid_at`, `status`, `is_paid`, `total_amount` (integer so'm, strings like `"84000.00"` accepted), creator = `user|creator|created_by`, settlement cashier = `cashier|payment_cashier` (`{id, name | first_name+last_name}`), `order_type`, `items_count`, `items[]` (`product{id,name,category}` or flat `product__*`, `quantity`, `price|unit_price`, `line_total|total_amount|subtotal`), `payments[]{method|payment_method, amount}` or a single `payment_method`.
- **Store** (`report-store.ts`): Electron's built-in `node:sqlite` `DatabaseSync` (synchronous, loaded by a runtime-built module name, `:60-80`), file `AlphaPOS\reporting\sales-reports.sqlite3`, WAL, `synchronous=NORMAL` (`:338-398`). Tables `report_orders` (order_id PK, display_id, order_number, created_at, paid_at, source_updated_at, business_date, status, is_paid, total_uzs, creator_id/name, cashier_id/name, order_type, item_count, captured_at), `report_order_items` (product, category, qty, unit/line price), `report_order_payments` (method, tendered). Upsert ignores snapshots older than the stored `updated_at` (`:138-155`). No retention: rows are kept forever.
- **Business day**: Asia/Tashkent, D 07:00 ≤ t < D+1 03:00; orders stamped 03:00-06:59 get no business date and appear in no report (`report-store.ts:625-661`). Sales = paid AND not cancelled (`:731-733`). Payment split: non-cash tenders first, CASH gets the remainder (tender includes change), rest `UNKNOWN` (`:697-729`).
- **Bot setup** (`reports:connectTelegram`): token format check, `getMe`, then `setMyName "Alfa POS Daily Reports"`, `setMyDescription`, `setMyShortDescription`, public commands `/start /help`, profile photo from the bundled `report-bot-avatar.jpg` (`telegram-report-bot.ts:238-265`, `telegram-api.ts:117-139`; avatar path `electron-main.ts:357-359`, shipped via `extraResources` in `quasar.config.ts`). Token stored encrypted with `safeStorage` in `AlphaPOS\telegram-reports.json` (`report-config.ts:101-127`); refused if OS encryption is unavailable.
- **Owner pairing**: `reports:createPairing` -> 24 random bytes base64url, SHA-256 hash stored, 10-minute expiry, link `https://t.me/<bot>?start=<token>` (`reporting-service.ts:541-556`); the first private chat sending `/start <token>` in time becomes the only owner (chat id + user id) (`telegram-report-bot.ts:457-509`), owner command menu is set for that chat, and a day summary is sent. Anyone else gets a "private" refusal (`:436-449`).
- **Owner commands** (`telegram-report-bot.ts:107-116, 541-577`): `/today` (day summary: paid orders, revenue, average check, cancelled count, per-cashier ranking with inline buttons `cashier:<id>` (max 12), payment-method and order-type breakdowns), `/yesterday`, `/week` (7-day totals + per-day lines + cashiers), `/cashiers`, `/orders` (15 per page, `⬅️ Oldingi` / `Keyingi ➡️` buttons `orders:<page>`), `/export` (today's orders as a UTF-8-BOM CSV document with spreadsheet-formula escaping, `:229-236, 767-811`), `/status` (stored count, last sync/capture, last error), `/help`. Every command first tries a backend reconcile and warns "⚠️ Backend bilan hozir sinxronlab bo'lmadi…" when it fails (`:579-591`). Messages use HTML parse mode, chunked at 4096 chars (`telegram-format.ts:318-375`). Texts are Uzbek.
- **Scheduled report**: after every long-poll iteration, if daily reports are enabled and local time ≥ `dailyTime` (default `03:10`, allowed 03:00-23:59, `report-config.ts:38-51`), the previous business day's "Kunlik yakuniy hisobot" is sent once (`lastDailyBusinessDate`); it requires a successful fresh reconcile, otherwise it keeps retrying (`telegram-report-bot.ts:177-186, 879-894`).
- **Telegram transport**: `getUpdates` long poll (`timeout: 25`, `allowed_updates: message, callback_query`), offset persisted after each update (`telegram-report-bot.ts:367-407`), 40 s per-request timeout (`telegram-api.ts:3, 47-82`), retry backoff 1 s -> 30 s honouring `retry_after`; Electron `net.fetch` so the Windows system proxy is used (`telegram-api.ts:33-45`). Errors are scrubbed of tokens (`telegram-report-bot.ts:409-414`, `reporting-service.ts:110-116`).
- **Backend response-time log** (opt-in `performanceLoggingEnabled`, main PC only, `reporting-service.ts:571-578`): renderer axios interceptor sends one record per API response (`boot/axios.ts:47-66, 109-120`); main appends `timestamp,method,endpoint,status,duration_ms,outcome` to `AlphaPOS\reporting\backend-response-times.csv`, endpoints normalised (`:id`, `:value`), compacted to the last 10 000 rows above 5 MB (`backend-performance-log.ts:41-44, 56-77, 171-222`); "send stats" mails the CSV + avg/P95/max to the owner (`reporting-service.ts:580-600`).
- **Status** (`reports:status`, `reporting-service.ts:481-521`): isMainPc, backend host, configured/running, bot name/username, paired owner, pairing expiry, preferences, stored order count, DB size (+wal/shm), earliest/latest business date, last sync/capture, pending outbox count, response-time stats, last error.
- `docs/operator-link.md:95-97` says phone/Telegram reporting uses the call records; no reporting code reads `operator-calls` (grep).

### 3.7 Settings / tweaks / kv-store

**`app-settings.json`** (`settings-handler.ts`, path `AlphaPOS\app-settings.json` `:94-97`; one-time copy from `<userData>\app-settings.json` `:101-113`; merged over defaults on load `:115-136`; cached in memory `:156-163`; written with plain `writeFileSync` `:138-153`):

| Section | Field | Default |
|---|---|---|
| receipt | `logoBase64` | `null` |
| receipt | `useDefaultLogo` | `true` |
| receipt | `thankYouMessage` / `showThankYouMessage` | `XARIDINGIZ UCHUN RAHMAT!` / `true` |
| receipt | `footerTitle` / `footerPhone` / `showFooterPhone` | `FIKR BILDIRISH UCHUN TEL:` / `+998 90 205 50 80` / `true` |
| receipt | `additionalFooterText` / `showAdditionalFooter` | `''` / `false` |
| receipt | `showQr` / `qrData` / `qrCaption` / `qrHandle` / `qrImageBase64` | `false` / `''` / `Telegram botimizga ulaning` / `@smartfood_bot` / `null` (QR PNG is rendered in the renderer and stored as a data URL) |
| receipt | `fontScale` | `1` (clamped 0.8-1.4 at print) |
| printer | `connectionType` | `'network'` (`'network'` = raw ESC/POS TCP, `'usb'` = Windows printer) |
| printer | `ip` / `port` | `192.168.123.100` / `9100` |
| printer | `usbPrinterName` | `''` (= OS default printer) |
| display | `companyName` | `SMART FOOD` |
| display | `logoBase64` | `null` (login + customer display logo) |
| display | `titleFontSize` | `'large'` (`small/medium/large/xlarge`) |
| display | `brandColor` / `readyColor` / `headerTextColor` | `#3a5bdb` / `#15935a` / `#ffffff` |
| display | `clientDisplayEnabled` | `true` |

No validation: each `save*` replaces the whole section with what the renderer sent (`:207-291`).

**Tweaks** (`tweaks-handler.ts`): granular settings keyed by string with a scope `'this-pc'` or `'global'`; the scope decision itself is stored globally (`global.scopes[key]`). Files: `AlphaPOS\tweaks.local.json` (this PC), `AlphaPOS\tweaks.global.json` (main PC = source of truth), `AlphaPOS\tweaks.global.cache.json` (secondary cache) (`:42-50`). Main PC serves globals over HTTP on `0.0.0.0:8770`: any GET returns `{version, scopes, values}`, any POST `{key, value?, scope?}` applies and returns the new state; `Access-Control-Allow-Origin: *`, no auth, 1 MB body cap (`:109-156`). Secondaries GET `http://<main-ip>:8770/settings` at start and every 30 s and POST global writes there (`:160-228, 307-311`); 4 s timeout; offline -> keep cache; payload shape-checked (`:84-93`). Keys in use: `print.{HALL,DELIVERY,PICKUP}.before` / `.after` (defaults before: HALL false, DELIVERY true, PICKUP true; after: all true; BEFORE wins) (`src/composables/usePrintPolicy.ts:13-29`), `receipt.size.{meta,delivery,items,total,grand,orderno,footer}` (default 1, range 0.6-2) (`src/composables/useReceiptSizes.ts:18-35`); both default to scope `global`. Main reads tweaks only for receipt sizes (`print-handler.ts:12-18`, `getTweakValue` `tweaks-handler.ts:74-79`). Export/import: native dialogs, file `alphapos-sozlamalar.json` with `{local, global}`; import merges (`:271-305`).

**kv-store** (`kv-store.ts`): electron-store `AlphaPOS\kv-store.json`, atomic writes, no encryption, `clearInvalidConfig: true` (a corrupt file is silently reset to empty) (`:21-25`); one-time import from `<userData>\kv-store.json` when empty (`:45-60`). Every set/delete/clear broadcasts the full store to all windows (`:65-72`) and notifies in-process listeners (`onKvChanged`, used by reporting, `:27-43`). Main reads `pos:IpAdress` (`device-role.ts:10`), `auth_token` (`reporting-service.ts:643`), `pos:orderTypeLabels` (`receipt-template.ts:76`). All other keys are renderer-owned (§4.3).

### 3.8 Auto-update

- `electron-updater` with the `github` provider: owner `otabek-2702`, repo `smart-pos-releases` (public), `releaseType: release` (`quasar.config.ts:198-209`); NSIS target, `oneClick: false`, user may change install directory, desktop + start-menu shortcuts (`:211-222`). No code-signing configuration; `docs/RELEASING.md:51-52` confirms the installer is unsigned.
- `autoDownload = false`, `autoInstallOnAppQuit = false` (`update-handler.ts:70-72`). Automatic check 8 s after launch and every 6 h, packaged builds only (`:140-152`); dev builds report `not-available` (`:96-101`).
- State machine pushed on `updater:state`: `idle -> checking -> available | not-available -> downloading (percent) -> downloaded | error` (`:16-32, 74-93`). Release notes normalised to text (`:54-63`).
- Install: `quitAndInstall(false, true)` = run the NSIS installer with UI, relaunch after (`:134-138`).
- Gate: only in the renderer (`src/pages/UpdatePage.vue`: manager PIN verified by `/auth-login`, or tech code `RF-UPDATE-2026` overridable via kv `pos:techSupportCode`, `UpdatePage.vue:240-244`, `docs/RELEASING.md:43-46`). The IPC handlers themselves have no gate.
- Release pipeline: pushing a `v*` tag runs `.github/workflows/release.yml` on `windows-latest`: checks `RELEASES_TOKEN`, `npm ci`, `npx quasar build -m electron --publish always` with `GH_TOKEN` (`release.yml:11-50`), opens an Issue on failure (`:52-66`). CI (`ci.yml`) runs lint, vue-tsc, vitest and an Electron build smoke on Windows for every push/PR.

### 3.9 System handler

See the `system:*` rows in 3.1. Details: OS panels via `shell.openExternal` (Windows URIs) or fixed `exec` strings on macOS/Linux, no user input reaches `exec` (`system-handler.ts:15-69`); local IPs assume /24 (`:98-103`); TCP probe connect-only, so it proves the port is open, not that it is the Alpha backend (`:115-136`); full /24 scan takes up to ~6.4 s (254 hosts / 32 workers × 800 ms, `:151-175`); a new scan cancels the old one (`:201-214`).

### 3.10 What a non-Electron rewrite must replace

1. Silent printing to a named Windows printer at a custom page size (80 mm × content height) and raw ESC/POS over TCP 9100 with HTML->bitmap rasterisation and dithering.
2. Second-monitor customer display: detect displays, open a fullscreen kiosk window on the secondary monitor, auto-reopen, live restyle.
3. Kiosk shell: fullscreen/kiosk, single instance, block popups.
4. Machine-wide persistent config under `%PROGRAMDATA%\AlphaPOS` (kv store, app settings, tweaks, operator identity, report DB) shared by all windows with change broadcast.
5. LAN servers: WebSocket :8765 + UDP :8766 (phone link), HTTP :8770 (global tweaks), HTTP :8771 (report refresh relay).
6. Background service independent of the UI: SQLite sales archive, durable outbox, backend reconcile, Telegram long-poll bot, scheduled daily report, CSV exports.
7. OS integration: Wi-Fi flyout / network / printer settings deep links, local IPv4 enumeration, raw TCP probes and /24 port scan, native file Save/Open dialogs (tweaks export/import), OS-protected secret storage (Telegram token).
8. Self-update from GitHub Releases (electron-updater + NSIS).

### 3.11 Renderer-side notes on native use

**One print call, five hand-built payloads.** The renderer prints only through `window.electron.printer.printReceipt(payload)`. The payload is `PrintReceiptData`: `{displayId, orderType, cashierName, items:[{name, quantity, price}], total, subtotal?, discountPercent?, description?, address?, phoneNumber?}` (`src-electron/print-handler.ts:108-121`). It carries no per-item notes, customer name, payment lines or change. It is built by hand in five places, and the copies have drifted:

| Call site | When |
|---|---|
| `src/pages/CreateOrderPage.vue:504-521` | print-before, at order creation |
| `src/components/PaymentConfirmationDialog.vue:869-882` | manual "Chek chiqarish" (Print check); uses the undiscounted total |
| `src/components/PaymentConfirmationDialog.vue:900-915` | print-after, once paid; adds `subtotal` and `discountPercent` |
| `src/components/OrderInfoDialog.vue:243-253` | reprint |
| `src/composables/useTelegramReceiptPrintJobs.ts:101-114` | Telegram print jobs |

Neither the renderer nor the main process does any kitchen, category or printer routing (§3.2).

**Report capture.** `window.electron.reports.capture(orderId, kind)` is called after create (`CreateOrderPage.vue:756`), pay (`PaymentConfirmationDialog.vue:950`) and cancel (`:996`). The kind `updated` is never sent.

**Cross-window kv sync.** `window.electron.kv.onChanged` is subscribed at module load by `src/utils/storage.ts:39` and by five composables:

- `usePaymentMethods.ts:77`
- `usePaymentPrefs.ts:42`
- `useDiscountPolicy.ts:33`
- `useOrderTypes.ts:44`
- `useCategoryLayout.ts:24`

None unsubscribes, and each one rebuilds its state on every write of any key (§6.7).

**Browser features in use that need no Electron:**

- Web Audio beep on the KDS (`src/pages/KDSPage.vue:298-334`).
- `HTMLAudioElement` playing `src/assets/sounds/notifier.wav` on the customer display (`src/pages/ClientDisplayPage.vue:368-378`).
- `EventSource` for the order stream (`src/composables/useOrderStream.ts:99`).
- A no-cors `fetch` internet probe (`src/composables/useNetworkStatus.ts:124`).
- `navigator.clipboard` (`NetworkDiagnostics.vue:522`, `TelegramReportsSettings.vue:557-566`).
- `FileReader` for logo uploads (`ReceiptSettings.vue:557-561`, `DisplaySettings.vue:617-622`).
- The `qrcode` library for the receipt QR, staff login QR, operator pairing QR and Telegram pairing QR (`src/utils/qr.ts:12-19`, `src/stores/operator.ts:221`).

## 4. Locally stored settings

All persistent state lives on each PC. There are four stores:

1. **kv-store**: `kv-store.json`, electron-store, written through `src/utils/storage.ts`. The renderer loads all of it into memory at boot and receives a full copy whenever any window writes.
2. **`app-settings.json`**: the `receipt`, `printer` and `display` sections, written through `window.electron.settings`.
3. **Tweaks**: `tweaks.local.json`, plus `tweaks.global.json` on the main PC, which the other PCs mirror over the LAN.
4. **localStorage**: one key, `pos:virtualKeyboardEnabled`.

Only the **global tweaks** are shared between PCs, through the main PC's unauthenticated HTTP server on `:8770` (§3.7). Everything else is configured separately on every till.

### 4.1 Files on disk (`%PROGRAMDATA%\AlphaPOS`, machine-wide, survives reinstall)

| Key / file | Store | Read/written at (file:line) | Controls | Per-PC or shared |
|---|---|---|---|---|
| `kv-store.json` | electron-store, atomic, plaintext, reset-on-corruption | `kv-store.ts:21-25, 82-110` | the renderer's whole key/value store (server IP, auth token + user, UI prefs, business config such as order-type labels / payment methods / discount policy / category layout — see §4.3); main reads `pos:IpAdress` (`device-role.ts:10`), `auth_token` (`reporting-service.ts:643`), `pos:orderTypeLabels` (`receipt-template.ts:76`) | per-PC. Token/IP/UI prefs are legitimately per-PC; the business config keys in it are not synced to other tills and should be shared |
| `app-settings.json` | plain JSON, non-atomic `writeFileSync` | `settings-handler.ts:94-153, 180-305` | `receipt` (logo, footer texts, QR, font scale), `printer` (network/usb, ip, port, Windows printer name), `display` (company name, logo, title size, brand/ready/header colours, customer-display toggle) | per-PC. Only `printer` is inherently per-PC; receipt template and display branding should be shared (today each till is configured separately, while receipt SIZES are global tweaks) |
| `tweaks.local.json` | JSON, non-atomic | `tweaks-handler.ts:42-44, 233-251` | values of tweaks whose scope is `this-pc` | per-PC |
| `tweaks.global.json` | JSON, non-atomic | `tweaks-handler.ts:45-47, 101-107, 295-302` | global tweak values + per-key scope decisions (`print.<TYPE>.before/after`, `receipt.size.<part>`) | shared (main PC is the source of truth, served on :8770) |
| `tweaks.global.cache.json` | JSON | `tweaks-handler.ts:48-50, 195-228, 235` | secondary's offline copy of the globals | cache of shared |
| `operator-link.json` | electron-store, atomic | `operator-handler.ts:73-86, 224` | phone-link device id, secret token, receiving on/off | per-PC |
| `operator-calls\records\<sha256(id)>.json` | one JSON per call, fsync + rename | `operator-call-archive.ts:61-95` | phone call records (write-only, never pruned) | per-PC |
| `operator-calls\customer-names.json` | JSON, fsync + rename | `operator-call-archive.ts:68, 97-107` | phone digits -> last customer name, used to greet repeat callers | per-PC (each till learns separately) |
| `telegram-reports.json` | JSON, temp + rename | `report-config.ts:54-92, 101-210` | safeStorage-encrypted bot token, bot identity, owner (chat id, user id, name, username, paired at), pairing hash + expiry, Telegram update offset, `preferences {dailyEnabled: true, dailyTime: '03:10', performanceLoggingEnabled: false}`, `lastDailyBusinessDate` | main PC only |
| `reporting\sales-reports.sqlite3` (+`-wal`, `-shm`) | SQLite (node:sqlite) | `report-store.ts:20, 100-118, 338-398` | local sales archive (orders, items, payments) | main PC only |
| `reporting\refresh-outbox.jsonl` | JSONL journal, fsync | `report-outbox.ts:73-190` | pending order refreshes | every PC |
| `reporting\sync-state.json` | JSON, temp + rename | `reporting-service.ts:146-169` | reconcile watermark `{updatedAt}` | main PC |
| `reporting\backend-response-times.csv` | CSV, ≤5 MB then last 10 000 rows | `backend-performance-log.ts:41-44, 171-222` | opt-in API timing log | main PC |
| `%TEMP%\smartpos-receipt-<ms>.html` | temp file | `print-handler.ts:135-136, 202-206` | one per USB print, deleted after | transient |
| `Desktop\receipt-test-<ms>.png` | file | `print-handler.ts:399-403` | only from the unreachable `print-test-save` | — |
| Electron `userData` (per Windows user) | Chromium profile | `persist-path.ts:19`, `kv-store.ts:51`, `settings-handler.ts:105` | renderer `localStorage` (e.g. `pos:virtualKeyboardEnabled`), legacy kv/settings migrated from here, and (Uncertain) the OS-crypt key safeStorage depends on | per Windows user |

Defaults that matter for the rewrite: printer `network` `192.168.123.100:9100`; receipt footer phone `+998 90 205 50 80`, QR handle `@smartfood_bot`; display company `SMART FOOD`, brand `#3a5bdb`, ready `#15935a`; customer display ON; daily Telegram report ON at 03:10; operator link OFF.

### 4.2 `app-settings.json` fields and tweak keys, with defaults

| Key | Store | Read/written at (file:line) | Controls | Per-PC or shared |
|---|---|---|---|---|
| `receipt.logoBase64` (null), `receipt.useDefaultLogo` (true) | `app-settings.json` | `ReceiptSettings.vue:14-43,545-566`; print: `src-electron/print-handler.ts:246-249,275-277,337-339,374-376` | Receipt logo: bundled default or an uploaded data URL (up to 2 MB file) | Per PC today; should be **shared** (branding) |
| `receipt.thankYouMessage` ('XARIDINGIZ UCHUN RAHMAT!'), `receipt.showThankYouMessage` (true) | `app-settings.json` | `ReceiptSettings.vue:50-73` | Thank-you line in the footer | Per PC; should be shared |
| `receipt.footerTitle` ('FIKR BILDIRISH UCHUN TEL:'), `receipt.footerPhone` ('+998 90 205 50 80'), `receipt.showFooterPhone` (true) | `app-settings.json` | `ReceiptSettings.vue:138-173` | Feedback phone line | Per PC; should be shared |
| `receipt.additionalFooterText` (''), `receipt.showAdditionalFooter` (false) | `app-settings.json` | `ReceiptSettings.vue:176-199` | Extra multi-line footer | Per PC; should be shared |
| `receipt.showQr` (false), `receipt.qrData` (''), `receipt.qrCaption` ('Telegram botimizga ulaning'), `receipt.qrHandle` ('@smartfood_bot'), `receipt.qrImageBase64` (null) | `app-settings.json` | `ReceiptSettings.vue:76-135,365-393` | Receipt QR block; the PNG is generated in the renderer and stored | Per PC; should be shared |
| `receipt.fontScale` (1) | `app-settings.json` | No UI any more; still applied at `ReceiptSettings.vue:322` and `src-electron/receipt-template.ts:242` | Global receipt text scale (hidden legacy) | Per PC |
| `printer.connectionType` ('network'), `printer.ip` ('192.168.123.100'), `printer.port` (9100), `printer.usbPrinterName` ('') | `app-settings.json` | `PrinterSettings.vue:16-81,253-281` | The single receipt printer | **Per PC** (correct) |
| `display.companyName` ('SMART FOOD'), `display.titleFontSize` ('large') | `app-settings.json` | `DisplaySettings.vue:128-165` | Client display title | Per PC; should be shared |
| `display.logoBase64` (null) | `app-settings.json` | `DisplaySettings.vue:168-208,604-627`; `IndexPage.vue:133-138`; `ClientDisplayPage.vue:73` | Login-picker and customer-display logo (up to 1 MB file) | Per PC; should be shared |
| `display.brandColor` ('#3a5bdb'), `display.readyColor` ('#15935a'), `display.headerTextColor` ('#ffffff') | `app-settings.json` | `DisplaySettings.vue:211-383` | Customer display colours (gradient and tints derived from them) | Per PC; should be shared |
| `display.clientDisplayEnabled` (true) | `app-settings.json` | `DisplaySettings.vue:16-32`; `IndexPage.vue:284-330`; main `electron-main.ts:206-214,229-234` | Auto-open of the second-monitor customer window | **Per PC** (correct) |
| `print.HALL.before` (false), `print.HALL.after` (true), `print.PICKUP.before` (true), `print.PICKUP.after` (true), `print.DELIVERY.before` (true), `print.DELIVERY.after` (true) | tweaks, default scope global | `usePrintPolicy.ts:15-34`; UI `PrintPolicyRow.vue:40-64`; read at `CreateOrderPage.vue:766`, `PaymentConfirmationDialog.vue:894` | Auto-print the receipt before or after payment, per order type | Global by default; switchable per key |
| `receipt.size.meta`, `.delivery`, `.items`, `.total`, `.grand`, `.orderno`, `.footer` (1.0, range 0.6–2.0) | tweaks, default scope global | `useReceiptSizes.ts:18-35`; UI `ReceiptSettings.vue:227-347`; print `src-electron/print-handler.ts:11-15` | Per-part receipt font multipliers | Global by default |
| `global.scopes[<key>]` | `tweaks.global.json` (main PC), `tweaks.global.cache.json` (other PCs) | `useTweaks.ts:71,94-105`; `tweaks-handler.ts:101-107` | The this-PC/global decision for each tweak key; one decision for all tills | Shared |
| `tweaks.local.json` `values` | file, per PC | `tweaks-handler.ts:42-44,246-251` | Values of tweaks whose scope is "this-pc" | Per PC |
| Telegram report preferences: `dailyEnabled` (true), `dailyTime` ('03:10'), `performanceLoggingEnabled` (false); bot token (encrypted, per the UI text); paired owner | main-process reporting store (§3.6) | edited at `TelegramReportsSettings.vue:234-312,576-586` | Daily report schedule and backend timing log | Main PC only |

File locations: `%PROGRAMDATA%\AlphaPOS\` holds `app-settings.json`, `kv-store.json`, `tweaks.local.json`, `tweaks.global.json` and `tweaks.global.cache.json` (`src-electron/persist-path.ts`, `settings-handler.ts:94-97`, `tweaks-handler.ts:42-50`).

Not stored anywhere local: categories, products, users, roles and couriers are backend data. Payment methods are a backend catalogue cached in kv `pos:paymentMethods` at login (`src/composables/usePaymentMethods.ts:21,87-99`; §1.3); there is no settings UI for them.

### 4.3 kv-store and localStorage keys (renderer)

Every key the code reads or writes is listed. "Today" is how it behaves now; "Should be" is the recommended placement for the rewrite.

| Key | Written / read at | Controls | Today | Should be |
|---|---|---|---|---|
| `pos:IpAdress` | written `src/pages/IndexPage.vue:57,359`; read `src/boot/axios.ts:103`, `src/composables/useDeviceRole.ts:26`, `src-electron/device-role.ts:10`, `src/pages/settings/UsersSettings.vue:387` | backend host; a loopback value makes this PC the "main PC" | per PC | per PC |
| `auth_token` | written `src/pages/PinPage.vue:237`; removed `IndexPage.vue:377` (on every picker mount), `LogOutButton.vue:77`, `src/boot/axios.ts:126`; read `axios.ts:72`, `useOrderStream.ts:52`, `src/stores/operator.ts:238,423`, `src-electron/reporting/reporting-service.ts:643` | bearer session; also how the customer display window and the main-process report sync authenticate | per PC, plaintext, broadcast to every window | per PC, in OS-protected storage, never broadcast |
| `auth_user` | written `PinPage.vue:238`; removed with the token; read `src/composables/usePermissions.ts:38` and several dialogs | cached user object with role, which drives all client-side permission decisions | per PC | per PC (session) |
| `pos:orderTypeLabels` | `src/composables/useOrderTypes.ts:28,36,64`; main `src-electron/receipt-template.ts:76` | names of HALL / PICKUP / DELIVERY on every screen and on receipts | per PC | shared |
| `pos:paymentMethods` | `src/composables/usePaymentMethods.ts:21,70,93` | cache of the backend payment catalogue, including raw SVG icons | per PC cache | cache of backend data |
| `pos:paymentPrefs` | `src/composables/usePaymentPrefs.ts:17,35,55`; UI `DisplaySettings.vue:587-602` | payment buttons grid or vertical; quick-amount buttons | per PC | shared, or per PC by explicit choice |
| `pos:discountPolicy` | `src/composables/useDiscountPolicy.ts:18,26,45`; UI `DiscountSettings.vue:98-113` | whether cashiers may discount, and the 4-digit PIN in **plaintext** | per PC | shared; PIN checked by the server |
| `pos:categoryLayout` | `src/composables/useCategoryLayout.ts:11,17,36`; UI `DisplaySettings.vue:581-584` | category chips in one scrolling row or wrapped | per PC | per PC or shared |
| `pos:instantProductIds` | `src/composables/useInstantProducts.ts:17,21,47` | ids of "instant" products (drinks, ready-made) that never auto-print | per PC cache, rebuilt at every login | backend product flag |
| `pos:pending-payment:<orderId>` | `src/utils/paymentCheckout.ts:169-171,194-227` | payment idempotency attempt `{fingerprint, key}` | per PC, never expires | per PC, with expiry and a recovery UI |
| `pos:appTheme` | `src/composables/useTheme.ts:12,23,31` | light or dark | per PC | per PC or per user |
| `pos:vkLayout` | `src/components/virtual-keyboard/VirtualKeyboard.vue:238-242,358,378` | last on-screen keyboard language (EN / UZ-Latin / UZ-Cyrillic / RU) | per PC | per PC |
| `pos:kdsCols` | `src/pages/KDSPage.vue:140-146` | KDS columns: 3–6 or auto | per PC | per PC |
| `pos:kdsMuted` | `KDSPage.vue:149-153` | KDS new-order beep mute | per PC | per PC |
| `pos:kdsTheme` (+ legacy `pos:kdsDark`, read only) | `KDSPage.vue:166-176` | KDS theme: light, dark or blue | per PC | per PC |
| `pos:supportPhone` | read only, `IndexPage.vue:31-34`; **no writer anywhere** | support phone on the diagnostics screen; default is the placeholder `+998 90 000 00 00` | never set | shared, set by the vendor |
| `pos:techSupportCode` | read only, `src/pages/UpdatePage.vue:265`; **no writer anywhere** | overrides the hard-coded update code `RF-UPDATE-2026` | never set | a server-checked authorisation, not a client secret |
| `pos:virtualKeyboardEnabled` | **localStorage**, `src/boot/virtual-keyboard.ts:4-17`; toggled `IndexPage.vue:186-189` | whether the on-screen keyboards render at all (default on) | per Windows user (Chromium profile), unlike everything else | per PC |

Values that exist only in memory and are lost on reload:

- the operator's recent calls, known names and lookup cache (`src/stores/operator.ts:127-151`)
- the KDS caches of Telegram-origin orders and instant products (`KDSPage.vue:242-243`, `useKdsOrders.ts:63-64`)
- the internet-warning "don't show this session" flag (`InternetWarningDialog.vue:77`)
- the payment dialog's unlock state

### 4.4 Per-PC vs shared: recommendation for the rewrite

Today every till is configured separately, except the global tweaks. Several defects in §6 come from this:

- tills show different order-type labels;
- each till has its own promo PIN and its own cashier-discount rule;
- receipts look different from till to till;
- a "back up all settings" export misses most settings.

**Keep per PC** (hardware or location specific):

- server address
- printer connection type, IP/port and Windows printer name
- customer display auto-open
- KDS columns, mute and theme
- on-screen keyboard on/off and language
- light/dark theme
- operator-link identity and pairing
- the session token

**Make shared** (restaurant-wide business configuration):

- order-type labels
- receipt template: texts, logo, QR and per-part sizes
- print policy per order type
- customer display branding: name, logo, colours, title size
- payment-screen quick amounts and layout
- discount policy, with the authorising PIN checked by the server rather than stored on the till
- support phone
- Telegram report preferences (these already live only on the main PC)

**Serve from the backend** instead of caching locally:

- payment methods
- instant-product flags
- the update authorisation (today a hard-coded client-side code)

**Caveat on today's "global" tweaks.** The per-key scope choice ("Shu PC" (This PC) versus "Hammasi" (All PCs)) is itself stored in the shared map. Choosing "this PC" on one till therefore switches that key to local values on every till (§6.1, settings).

## 5. Background work

Timers, intervals, listeners and long-lived connections, by process and window, with whether each is cleaned up.

### 5.1 Renderer: app-wide loops, KDS, customer display, operator, update

| What | Interval / trigger | File:line | Cleaned up? |
|---|---|---|---|
| KDS order poll (`GET /orders`, all pages) | 3 s `setInterval` + mount | `KDSPage.vue:371-384`, `:410-411` | yes, on unmount (`:414-416`) |
| KDS SSE-triggered refresh | every order event | `KDSPage.vue:399-403` | yes (stream closed on unmount) |
| KDS ticket timer | 1 s `setInterval` per PREPARING card | `OrderCard.vue:142-176` | yes (unmount / status change) |
| KDS new-order beep | new id on PREPARING tab | `KDSPage.vue:343-356` | n/a; AudioContext closed on unmount (`:421-423`) |
| KDS gesture listeners (pointerdown/keydown once), resize listener | event | `KDSPage.vue:405-409` | yes (`:417-419`) |
| Client display poll (`GET /orders/client-display`) | 3 s `setInterval` + mount | `ClientDisplayPage.vue:495-499` | yes (`:504`) |
| Client display clock | 1 s `setInterval` (flip animation each second) | `ClientDisplayPage.vue:500`, `:37-67` | yes (`:505`) |
| Client display "ready" takeover | 2 s show + 1 s gap per queued order, sound each | `ClientDisplayPage.vue:382-409` | loop not cancelled on unmount (harmless) |
| Client display new-ready highlight reset | 2 s `setTimeout` | `ClientDisplayPage.vue:458-460` | not cleared (harmless) |
| SSE `/orders/stream` | persistent EventSource per page; backoff 2 s -> 30 s; 2 s retry loop while no token | `useOrderStream.ts:41-42`, `:71-96`, `:125-135` | yes (`:142-145`) |
| Backend probe `/healthz` | 8 s per window, plus online/offline/visibility | `useNetworkStatus.ts:53`, `:166-175` | refcounted; MainLayout keeps it alive for the window lifetime |
| Internet probe `ya.ru/favicon.ico` | 30 s per window | `useNetworkStatus.ts:58-64`, `:171` | same |
| License poll `/api/licensing/status` | 30 s per window + on license 503 | `useLicenseStatus.ts:70`, `:121-125` | same |
| Operator button hold timer | 650 ms | `OperatorModeButton.vue:58` | yes (`:82`) |
| Operator call events / state | IPC push from main | `operator.ts:184-186` | never unsubscribed (once per window) |
| Updater state | IPC push from main | `useAppUpdate.ts:49` | never unsubscribed (once per window) |
| Update pill pulse | infinite CSS animation while an update is pending | `OrdersPage.vue:984-993` | n/a |
| NetworkDiagnostics input focus | 100 ms `setTimeout` on mount | `NetworkDiagnostics.vue:366` | n/a |

### 5.2 Renderer: cashier screens

| What | Interval / trigger | File:line | Cleaned up? |
|---|---|---|---|
| Orders list poll | `setInterval` 3 s; skipped while the payment/info dialog is open; no in-flight guard | `OrdersPage.vue:539-560` | Yes, `onUnmounted` (`:579-582`) |
| SSE-driven refetch | Every stream event, no debounce | `OrdersPage.vue:566-571` | Via `useOrderStream` (§1.7, §2.2) |
| Telegram receipt print-job loop | Immediate + `setInterval` 5 s; 15 s back-off after a failure; paused while a dialog is open; only while OrdersPage is mounted | `useTelegramReceiptPrintJobs.ts:43-44,73-142`; started `OrdersPage.vue:576` | Yes, `stop()` (`:144-148`) on OrdersPage unmount |
| PIN focus keeper | `setInterval` 500 ms | `PinPage.vue:285-305` | Yes |
| Clock | Aligning `setTimeout` (<1 s) then `setInterval` 1 s | `AppClock.vue:51-63` | Interval yes; **the aligning timeout is not**, so an unmount within the first second leaks a 1 s interval |
| Create-order flash effects | `setTimeout` 300–400 ms per add/qty change | `CreateOrderPage.vue:429-450,647-649` | No (harmless) |
| Product search debounce | `setTimeout` 220 ms | `CreateOrderPage.vue:604-618` | Not cleared on unmount |
| Client lookup debounce | `setTimeout` 200 ms | `OrderDetailsDialog.vue:278-281` | Yes (`:359-362`) |
| Expense recipient search debounce | `setTimeout` 250 ms | `ExpensesPage.vue:463-466` | Not cleared |
| Keyboard press flash | `setTimeout` 120 ms | `VirtualKeyboard.vue:277-283` | Yes |
| Login-time background loads | Once per login: payment methods, instant products (up to 50 sequential pages), shift start | `PinPage.vue:242-250` | Fire-and-forget |
| kv change fan-out | Every kv write anywhere (main broadcasts the whole store) → 5 composables re-normalise + replace their refs | `useOrderTypes.ts:44`, `usePaymentMethods.ts:77`, `usePaymentPrefs.ts:42`, `useDiscountPolicy.ts:33`, `useCategoryLayout.ts:24` | Never unsubscribed (module singletons) |

### 5.3 Renderer: settings

| What | Interval / trigger | File:line | Cleaned up? |
|---|---|---|---|
| Telegram reports status poll (`reports.status()`) | Every 5 s while the page is open, main PC only | `TelegramReportsSettings.vue:648-659` | Yes, `clearInterval` on unmount |
| Receipt QR regeneration | 250 ms debounce on `showQr` / `qrData` changes | `ReceiptSettings.vue:366-373` | Pending timer is not cleared on unmount (harmless) |
| Receipt preview rebuild (`generateLocalPreview` → `v-html`) | Deep watch: every change to any receipt field, i.e. every keystroke | `ReceiptSettings.vue:357-363` | Unmount |
| Document listeners `focusin`, `focusout`, `mousedown` (virtual keyboard) | While inside `/settings` | `SettingsLayout.vue:379-389` | Yes |
| Short UI timeouts: drawer close 150 ms, scroll-into-view 350 ms, blur check 100 ms | On navigation and focus changes | `SettingsLayout.vue:159-164,199-202,351-359` | Not tracked (harmless) |
| Dialog autofocus 100 ms; drag-guard 100 ms | Opening create/edit dialogs; drag end | `CategoriesSettings.vue:286-288,302-304,380-382`; `ProductsSettings.vue:375-377,392-394`; `UsersSettings.vue:518-520,535-537` | Not tracked (harmless) |
| `tweaks:changed` subscription (renderer singleton) | From the first `useTweak` or `readTweak` call | `useTweaks.ts:49-56` | Never removed (singleton) |
| kv `onChanged` subscriptions in useCategoryLayout, usePaymentPrefs, useOrderTypes, useDiscountPolicy | Module load; fires on **every** kv write of any key | `useCategoryLayout.ts:19-28`; `usePaymentPrefs.ts:37-46`; `useOrderTypes.ts:40-48`; `useDiscountPolicy.ts:29-37` | Never removed (singletons) |
| Global-tweak fetch from the main PC (main process) | Every 30 s on secondary PCs; HTTP server on :8770 on the main PC | `src-electron/tweaks-handler.ts:112-156,308-311` | Interval never cleared (process-lifetime) |

### 5.4 Main process

| What | Interval / trigger | File:line | Cleaned up? |
|---|---|---|---|
| Customer-display health check (re-open on 2nd monitor) | every 5 min | `electron-main.ts:30, 216-221, 355` | yes, `before-quit` (`:382-385`) |
| Monitor hot-plug -> `setupWindows` | `screen` `display-added` / `display-removed` | `electron-main.ts:378-379` | no (app lifetime) |
| Update check | once at +8 s, then every 6 h (packaged only) | `update-handler.ts:140-152` | no |
| Global-tweak pull (secondary PCs) | at start + every 30 s; decided once at startup | `tweaks-handler.ts:307-311` | no |
| Tweaks HTTP server :8770 (main PC) | listening; decided once at startup | `tweaks-handler.ts:112-156, 307` | no |
| Operator WS :8765 + UDP :8766 | listening while enabled (restored at boot) | `operator-handler.ts:213-218, 249-369, 390` | yes, stop / `before-quit` (`:371-385, 411-413`) |
| Operator bind retry | every 5 s while binding fails | `operator-handler.ts:240-247` | yes (cleared in `closeSockets`, unref'd) |
| Report outbox processor | every 2 s on every PC, plus on capture and on login | `reporting-service.ts:33, 421, 426-429, 476-479` | yes, `stop()` (`:441-453`) |
| Report reconcile | every 10 min (main PC) + start + login + every Telegram command + daily report + "refresh now" | `reporting-service.ts:34, 432-437, 739-745, 788-795` | yes, `stop()` / role change |
| Report relay HTTP :8771 (main PC) | listening | `reporting-service.ts:726-737` | yes, `stop()` / role change |
| Telegram long poll | continuous (`getUpdates` timeout 25 s), backoff 1 s -> 30 s on errors | `telegram-report-bot.ts:367-407` | yes (abort on `stop()`) |
| Daily report check | after each poll iteration | `telegram-report-bot.ts:392, 879-894` | with the poll loop |
| kv change listener (role / token) | each kv write | `reporting-service.ts:422-431` | yes, `stop()` |
| Print windows | per print: 1 offscreen BrowserWindow (+ temp file for USB; + 200 ms wait + Jimp for network) | `print-handler.ts:132-208`, `html-to-image.ts:8-58`, `thermal-printer.ts:14-115` | yes (closed in `finally`/`catch`) |
| LAN scan | on demand: 254 connects, 32 parallel, 800 ms each | `system-handler.ts:151-175` | cancellable |
| Request timeouts | backend 10 s, Telegram 40 s, tweaks 4 s, printer socket 10 s, probe 100-10000 ms | `reporting-service.ts:182`, `telegram-api.ts:3`, `tweaks-handler.ts:170`, `thermal-printer.ts:101`, `system-handler.ts:194` | per request |

### 5.5 Sounds, notifications and request load

**Sounds.** There are exactly two:

- the KDS new-order beep: Web Audio, 880 Hz sine, 0.25 s, only for new order ids on the "JARAYONDA" (In progress) tab, mutable per PC (`src/pages/KDSPage.vue:298-356`);
- the customer display "order ready" chime, `notifier.wav`, played with a 2 s full-screen takeover for each newly ready order (`src/pages/ClientDisplayPage.vue:368-409`).

The cashier screens, operator calls and the main process make no sound. Incoming calls do not ring on the PC.

**OS notifications.** None: no `Notification` API, no Electron notifications, no tray icon.

**In-app feedback** mixes three mechanisms:

- blocking native `alert()` / `confirm()`, for example `CreateOrderPage.vue:774`, `PaymentConfirmationDialog.vue:519,974,988,1005` and most settings pages;
- vue3-toastify toasts that close after 1 s (`src/boot/toastify.ts:5-9`), used in shift close, expenses and several settings pages;
- inline error text everywhere else.

Quasar `Notify` is wired only in the dead `backend-listener` boot file.

**Request load per PC** (worked out from the code, not measured):

| Where | What runs |
|---|---|
| Cashier window on the orders board | `GET /orders` every 3 s and on every SSE event; `POST /orders/print-jobs/claim` every 5 s; `GET /healthz` every 8 s; the `ya.ru` internet probe every 30 s; `GET /api/licensing/status` every 30 s |
| Customer display window, if open | its own `GET /orders/client-display` every 3 s, its own SSE stream, and its own copies of the healthz, internet and licence loops (it mounts `MainLayout` too) |
| KDS PC | pages through **all** PREPARING or READY orders every 3 s and on every SSE event, plus the same three app-wide loops |
| Main process, every PC | report outbox tick every 2 s |
| Main process, secondary PCs | global-tweak pull every 30 s |
| Main process, main PC | reconcile every 10 min; continuous Telegram long poll |
| Main process, all PCs | update check every 6 h |

**Synchronous disk work on the main thread:** settings and tweak JSON writes, an outbox `fsync` per event, a call-archive `fsync` per record, every SQLite query, and the logo file reads at print time (`src-electron/settings-handler.ts:147`, `src-electron/reporting/report-outbox.ts:89-98`, `src-electron/reporting/report-store.ts:68-80`, `src-electron/print-handler.ts:67-101`).

## 6. Defects

Everything here was read in the code. "Uncertain" marks items whose effect depends on the backend, the OS or runtime behaviour that cannot be confirmed from this repo. Section 6.0 is the short list. Sections 6.1–6.9 are the full lists, grouped by kind and then by area:

- cashier flow (§1.2–1.6)
- settings (§1.13)
- KDS, customer display, operator mode, network, licence and update (§1.7–1.12)
- main process (§3)

### 6.0 The defects that matter most for the rewrite

1. **A CHEF cannot log out.** The KDS has no logout control, and the guard sends CHEF back to `/kds` from every route, including the user picker. Changing user on a kitchen PC needs a 401 or a manual kv edit (`src/router/index.ts:49-51`; `src/pages/KDSPage.vue:1-119`). Verified.
2. **Payment is reachable only under the "To'lanmagan" (Unpaid) filter.** The row tap picks the dialog from the active filter, not from the order's state. An unpaid order tapped under any other filter opens the read-only info dialog (`src/pages/OrdersPage.vue:356-360`). Verified.
3. **With the on-screen keyboard off, key fields cannot be typed at all.** The keyboards render nothing (`NumericKeyboard.vue:2`, `VirtualKeyboard.vue:4`), and the fields are buttons or read-only inputs. Affected:
   - customer phone, address, note and name (`OrderDetailsDialog.vue:31-62`)
   - promo code (`PaymentConfirmationDialog.vue:143-151`)
   - expense comment and recipient search (`ExpensesPage.vue:133-138,186-189`)
   - the courier account form (`CourierQrSettings.vue:34-47`)

   Verified.
4. **Shift close can log out without closing the shift.** The confirm button is disabled only while saving (`src/components/ShiftCloseDialog.vue:60`). An early tap, or a failed `GET /shifts/current` (which returns `null`, `useShift.ts:49-58`), shows "Ochiq smena topilmadi" (No open shift found) and logs out with the shift still open (`ShiftCloseDialog.vue:142-153`). Verified.
5. **Fresh-install IP bug.** With no saved IP, the settings field is prefilled with `api.defaults.baseURL` (`http://127.0.0.1:8000`). Saving it unchanged stores the URL as the host, so the next boot builds `http://http://127.0.0.1:8000:8000`, and the main PC no longer counts as loopback (`IndexPage.vue:285,359-362`; `src/boot/axios.ts:103-104`; `useDeviceRole.ts:24-31`). Verified.
6. **Business settings are per PC although the UI says "everywhere".** This covers order-type labels, the discount policy with its plaintext PIN, the receipt template and the display branding. Separately, the "Shu PC" (This PC) scope is shared by all tills (§4.4; `useOrderTypes.ts:27-28`; `useTweaks.ts:94-105`). Verified.
7. **Print policy is wrong right after launch, and can double print.**
   - The first `readTweak()` returns hard-coded defaults while the tweak state is still loading (`src/composables/useTweaks.ts:49-56,111-117`).
   - A DELIVERY order switched to HALL in the payment dialog prints both before and after payment (`CreateOrderPage.vue:766` vs `PaymentConfirmationDialog.vue:894`).

   Verified.
8. **Security cluster:**
   - `webSecurity: false` on both windows, with no navigation guard.
   - An unauthenticated LAN settings server on `0.0.0.0:8770` with CORS `*` that can rewrite print policy for every till.
   - The bearer token stored in plaintext under ProgramData, broadcast to every window and sent in the SSE URL.
   - A never-rotating operator `ws://` token.
   - A client-side-only discount PIN and a hard-coded update code `RF-UPDATE-2026`.
   - `v-html` of backend SVG icons.
   - Device settings on the login screen open to anyone.

   Details in §6.6. Verified.
9. **The customer display is a second full copy of the app.**
   - It runs every app-wide poller again.
   - It shows the licence lock screen with org name, email and balance to customers.
   - It keeps using the old server after an IP change, because only the cashier window reloads (`src/layouts/MainLayout.vue:1-46`; `src/router/routes.ts:48-53`; `LicenseBlockedScreen.vue:10`; `src/boot/axios.ts:103-104`).

   Verified.
10. **Printing is fragile** (§3.2):
    - no print queue;
    - a hidden BrowserWindow per print;
    - per-pixel Jimp dithering on the main thread;
    - Google Fonts fetched on every print, so offline receipts fall back to Arial;
    - the default logo is very likely not packaged;
    - failures are never shown to the cashier;
    - 80 mm only, no kitchen tickets, no item notes on the receipt.

    Verified (logo absence: very likely, not observed).
11. **Background jobs hang on UI state.**
    - Telegram receipt print jobs are claimed only while some till sits on the orders board with no dialog open (`OrdersPage.vue:545,576-581`).
    - The daily Telegram report and the report sync need a logged-in session on the main PC, but the user picker deletes the token every time it mounts (`IndexPage.vue:377-378`; `reporting-service.ts:642-646`).

    Verified.
12. **The orders list has races.** There is no in-flight or sequence guard, while a 3 s poll, every SSE event and filter changes all refetch, so a stale response can win. The 100-row cap has no pagination (`OrdersPage.vue:457-480,539-571`). Verified.
13. **Load on weak PCs.**
    - The KDS rebuilds the whole board every 3 s, and every ticket has its own 1 s timer re-running regex name matching.
    - SSE and polling run together on every page.
    - Every kv write re-renders five composables' consumers.
    - `backdrop-filter` blur appears 21 times in 12 components, mostly on full-screen overlays.
    - Several animations loop forever.
    - No list is virtualized.
    - `PaymentConfirmationDialog.vue` is 1841 lines; `CreateOrderPage.vue` is 1484.

    Details in §6.7. Verified (cost not measured).
14. **Settings files can silently reset.** `app-settings.json` and the tweak files are overwritten in place, and corrupt JSON loads as all defaults. The kv store uses `clearInvalidConfig`, so a corrupt kv file silently turns a till into a "main PC" (`settings-handler.ts:131-147`; `tweaks-handler.ts:52-65`; `kv-store.ts:24`). Verified.
15. **Closing the cashier window while the customer display is open leaves a headless app.** Launching the app again does nothing (`src-electron/electron-main.ts:40-45,288-290,387-391`). Verified (code path).

Also notable:

- No user, managers included, can pay an order created by someone else (`PaymentConfirmationDialog.vue:853-856`).
- PINs are sent as numbers, so a leading zero is lost (`PinPage.vue:229`). Whether login then fails depends on the backend: Uncertain.
- Orders cannot be edited after creation, although the backend has an endpoint for it (`BACKEND_TODO.md`).

### 6.1 Broken or half-built behaviour

#### Cashier flow

- **[broken]** **Can only pay from the "To'lanmagan" filter.** The row-tap handler picks the dialog by the active filter, not the order state. An unpaid order tapped under "Hammasi" or "Jarayonda" opens the read-only info dialog with no way to pay — `src/pages/OrdersPage.vue:356-360` — Verified
- **[broken]** **On-screen keyboard OFF makes several inputs impossible.** `NumericKeyboard` and `VirtualKeyboard` render nothing when the toggle is off (`NumericKeyboard.vue:2`, `VirtualKeyboard.vue:4`) and have no physical-key fallback. The affected fields are `<button>`s or read-only inputs, so customer phone/address/note/name (`OrderDetailsDialog.vue:31-62,156-170`), promo code (`PaymentConfirmationDialog.vue:143-151,403-409`) and expense comment/recipient search (`ExpensesPage.vue:133-138,186-189,207-213`) cannot be entered at all — Verified
- **[broken]** **PIN sent as a number.** Login posts `password: +enteredPin` (`PinPage.vue:229`; same in `UpdatePage.vue:277-278`), while user creation stores the PIN as a string (`src/pages/settings/UsersSettings.vue:562-563`). A PIN with a leading zero ("0123" becomes 123) most likely cannot log in — Verified client-side; backend comparison Uncertain
- **[broken]** **Shift close can log out without closing.** If "Smenani yakunlash" is tapped before `GET /shifts/current` resolves, or that call failed (`getCurrentShift` returns `null` on any error, `useShift.ts:49-58`), `confirm()` treats it as "no open shift", shows "Ochiq smena topilmadi" and logs out with the shift still open — `src/components/ShiftCloseDialog.vue:99-114,142-153` — Verified
- **[broken]** **Fresh-install IP prefill bug.** With no saved IP, the settings field is prefilled with `api.defaults.baseURL` ("http://127.0.0.1:8000"). Pressing "Saqlash" unchanged stores that URL as the host, so the next boot builds `http://http://127.0.0.1:8000:8000` — `IndexPage.vue:285,359-362`; `src/boot/axios.ts:103-104` — Verified
- **[broken]** **Double auto-print after a type change.** Print-before uses the type at creation (`CreateOrderPage.vue:766`); print-after uses the type changed in the payment dialog (`PaymentConfirmationDialog.vue:894`). A DELIVERY order (before=on) switched to HALL (after=on) prints twice — Verified (logic, default policy)
- **[broken]** **Manual print ignores discounts.** "Chek chiqarish" in the payment dialog prints `total: props.totalAmount` (undiscounted, no promo/percent fields), while the auto-print after payment prints the discounted total — `PaymentConfirmationDialog.vue:878` vs `:909-911` — Verified
- **[half-built]** **Per-item notes are lost after creation.** Notes are sent as `items[].detail` (`CreateOrderPage.vue:709`), but OrdersPage drops item descriptions when mapping the detail (`OrdersPage.vue:436-443`), so OrderInfoDialog's description line (`OrderInfoDialog.vue:124-126`) never shows. No print payload carries notes either (`src-electron/print-handler.ts:108-121`) — Verified
- **[half-built]** **Telegram receipts print only from the Orders board.** The claim loop starts and stops with OrdersPage (`OrdersPage.vue:576,581`) and pauses while a dialog is open. While every till is on Create order, KDS, Settings or the payment screen, Telegram orders do not print — Verified
- **[half-built]** **Nobody can pay someone else's order.** The cross-cashier block has no role exemption (managers too) and is stricter than the backend, which allows any staff to pay any order (`BACKEND_TODO.md` "Shared-till ownership") — `PaymentConfirmationDialog.vue:853-856,332`. Whether Telegram/operator orders carry a non-cashier creator that blocks till payment is Uncertain — Verified (client rule)
- **[half-built]** **Orders cannot be edited after creation.** There is no UI to edit phone/address/note/courier or add items to an existing order, although `PATCH /orders/{id}/details` is documented as shipped ("FE wiring pending", `BACKEND_TODO.md`). There is also no unpay/refund/reprint-with-changes path — Verified (no call sites)
- **[half-built]** **No shift UI beyond close.** There is no shift-open banner, no live per-method totals and no post-close summary (MONEY_SHIFT_SPEC §1.5), and no way to start a shift except logging in again; Expenses just says "avval smenani boshlang" (start a shift first) — `ExpensesPage.vue:274`; `ShiftCloseDialog.vue:16-23` — Verified. `notes` is always `''` (`ShiftCloseDialog.vue:156`)
- **[half-built]** **Expense categories may 403 for cashiers.** `GET /api/cashbox/categories/` returns 403 for CASHIER/MANAGER per `BACKEND_TODO.md` "Open". Because a category is mandatory (`ExpensesPage.vue:316-318`), cashiers may be unable to record any expense — Uncertain (depends on deployed backend)
- **[half-built]** `pos:supportPhone` is read but never settable, so the diagnostics screen always shows the fake `+998 90 000 00 00` — `IndexPage.vue:31-34` — Verified
- **[half-built]** **Shift starts for every role.** `ensureShiftStarted()` runs for every login, including CHEF (KDS-only) and MANAGER — `PinPage.vue:250` — Verified; whether the backend ignores it for CHEF is Uncertain
- **[half-built]** **Stuck pending payment.** Once a pay attempt is retained (network/409/5xx), any change of tenders on that order is refused with `PendingPaymentConflictError`. The dialog clears all lines on reopen (`PaymentConfirmationDialog.vue:825-846`), there is no UI to show, restore or discard the pending attempt, and `pos:pending-payment:*` keys never expire — `paymentCheckout.ts:194-215`; `PaymentConfirmationDialog.vue:959-962` — Verified
- **[half-built]** **Local/server total drift.** The payment total comes from the client (Create order: sum of local prices, `CreateOrderPage.vue:452-456`; discount: client-side `Math.round`, `PaymentConfirmationDialog.vue:688-690`), not from the server's order total. A server-side price or rounding difference would show as a payment mismatch — Uncertain
- **[half-built]** Quick note templates are one hard-coded string, and the comment claims "GET /clients?phone=" while the code calls `/clients/lookup` — `OrderDetailsDialog.vue:277,370` — Verified

#### Settings

- **The on-screen numpad breaks the Printer "Port" field.**
  - The Port field is `<input type="number">` (`PrinterSettings.vue:53-60`). SettingsLayout routes `type="number"` to the numpad (`SettingsLayout.vue:171-183`).
  - The numpad handler uses `selectionStart` and `setSelectionRange` (`SettingsLayout.vue:277-292`). For number inputs Chromium returns `null` for `selectionStart` and throws `InvalidStateError` on `setSelectionRange`. The result: the digit is prepended to the visible value, the synthetic `input` event at `:291` never fires, so `settings.port` does not change. Backspace does nothing (`:255-273`).
  - Code path verified; the runtime symptom is inferred from Chromium's selection-API rules. Verified.
- **Courier QR page is unusable when the virtual keyboard is turned off.** The "fields" are buttons with no real inputs and no keydown handling (`CourierQrSettings.vue:34-47`). Both embedded keyboards render nothing when `virtualKeyboardEnabled` is false (`VirtualKeyboard.vue:4`, `NumericKeyboard.vue:2`), so there is no way to enter the name or phone. Verified.
- **Telegram bot token cannot be entered on a touch-only till.** The token field has `data-no-keyboard="true"` (`TelegramReportsSettings.vue:121-130`). Electron registers no context menu anywhere, so there is no right-click paste either (grep of `src-electron`, `src`). A physical keyboard is required. Verified in code; whether sites have keyboards is unknown.
- **The first auto-print decision after app launch ignores the configured print policy.**
  - `readTweak()` calls `init()`, which starts the asynchronous `tweaks.get()`, and returns at once from the still-empty state, so the hard-coded defaults apply (`useTweaks.ts:49-56,111-117`).
  - The callers are `shouldPrintBefore` (`CreateOrderPage.vue:766`) and `shouldPrintAfter` (`PaymentConfirmationDialog.vue:894`). The tweak state is loaded nowhere else at boot, unless Printer or Receipt settings were opened first.
  - Example: with HALL set to "before payment", the first hall order of the session is not printed at creation; with DELIVERY "before" turned off, the first delivery order still prints. Verified (code path).
- **Global tweak writes are silently lost when the main PC is unreachable.**
  - The renderer ignores `{error:'main-unreachable'}` (`useTweaks.ts:84,99,103`; `tweaks-handler.ts:259-264`). The control keeps the optimistic value until the next 30 s fetch or broadcast overwrites it (`tweaks-handler.ts:195-209`). No error is shown.
  - The same applies to scope changes (`useTweaks.ts:94-105`). Verified.
- **"Bu kompyuter" / "Shu PC" (This PC) is not per PC.** The scope is stored in the shared `global.scopes` map (`useTweaks.ts:71,96,103`; `tweaks-handler.ts:101-103`). Choosing "Shu PC" on one till switches that key to local values on **every** till, and each till falls back to its own local value or the default. Verified (design flaw).
- **Backup export/import does not back up "all settings" as the page claims** (`BackupSettings.vue:38-41`).
  - Export writes only `{local, global}` tweaks (`tweaks-handler.ts:271-280`). It leaves out `app-settings.json` (receipt texts, logos, QR, printer, display colours) and kv (order-type labels, promo policy, payment prefs, category layout, server IP).
  - Importing on a secondary PC drops the `global` part but still reports success (`tweaks-handler.ts:295,304`). Verified.
- **Waiter/cashier login QR can point to the wrong server.** `server` is the **first** local IPv4 of the PC creating the user (`UsersSettings.vue:377-389`; order from `system-handler.ts:88-108`). On a secondary till the backend is not on that PC, and on a PC with several adapters (VPN, Hyper-V) the first may be the wrong one. Verified.
- **CHEF (kitchen) role is missing from user management.** CHEF accounts cannot be created, and existing CHEF users show the raw label "CHEF" (`UsersSettings.vue:302,319-333,445-447`). Yet the router has a CHEF-only KDS flow (`src/router/index.ts:49`). The CSS styles a non-existent `role-cook` (`UsersSettings.vue:846`). Verified.
- **The Roles editor has little effect inside the POS.** Client gating is decided by role (`src/composables/usePermissions.ts:41-51`): MANAGER passes every key except `*`, and CASHIER passes only `expenses.*` plus `auth_user.permissions`, which the comment says the backend does not reliably send (`usePermissions.ts:3-12`). Unchecking a manager permission therefore changes nothing in the POS UI. Verified in code; backend enforcement unknown.
- **Settings entry ignores partial permission sets.** `AdminSettingsButton` always opens `settings-receipt` (`AdminSettingsButton.vue:34-35`), and `/settings` also redirects there (`src/router/routes.ts:65-68`). A user with `settings.view` but without `receipt.manage` is bounced to Orders and can never reach the pages they hold. Verified; affects only custom permission sets.

#### KDS, customer display, operator mode, network, licence, update

- **[half-built]** Customer display `total_amount` (`ClientDisplayPage.vue:160-165`, `:209-210`) and the `.fullscreen-total*` styles including a `backdrop-filter` (`:868-911`) are never rendered; computed `colors.textColor` and `colors.readyLightBg` (`:228`, `:232`) are unused. — Verified
- **[half-built]** KDS preparation-target label is commented out (`OrderCard.vue:22-25`, `:135`) with dead `.preparation-target` CSS (`:347-356`), while `docs/kds-preparation.md:8-11` says targets are shown. KDSPage `.btn`/`.btn.secondary` rules (`KDSPage.vue:710-728`) and the commented `playDoubleBeep` (`:336-341`) are dead. — Verified
- **[half-built]** IncomingCallDialog open-order rows all navigate to the orders list, not to the tapped order (`IncomingCallDialog.vue:23-33`; `operator.ts:521-525`). — Verified
- **[broken UX]** A CHEF cannot log out. The KDS has no logout control (imports `KDSPage.vue:123-132`, template `:1-119`) and the guard redirects CHEF from every route, including the user picker, back to `kds` (`router/index.ts:49-51`); the "Ortga" button (`KDSPage.vue:113-116`) silently bounces back. Changing user on a kitchen PC needs a token expiry (401) or manual kv edits. — Verified
- **[broken]** Changing the server IP does not reach the customer-display window: axios `baseURL` is resolved once at boot (`src/boot/axios.ts:103-104`); the `kv:changed` sync only refreshes the cache (`src/utils/storage.ts:39-41`); only the main window reloads after an IP change. The display (and its SSE URL, `useOrderStream.ts:54`) keeps polling the old host until the app restarts or the window is recreated. — Verified by code reading
- **[privacy/UX]** On a license block the customer display shows the lock screen with org name, e-mail and balance: `LicenseBlockedScreen` has no `meta.fullscreen` check (`LicenseBlockedScreen.vue:10`, rows `:43-71`) and the display route is inside MainLayout (`MainLayout.vue:28`). `LicenseWarnBanner` deliberately hides billing from customers (`LicenseWarnBanner.vue:25-30`). — Verified
- **[design hazard]** The license overlay (z 6000, non-dismissible) covers `/update` too, so a license problem also blocks installing an app update from the till. — Verified
- **[fragile]** Customer-display colour helpers assume `#rrggbb` (`ClientDisplayPage.vue:246-287`); any other format produces NaN and an invalid gradient. — Verified (Display settings does not validate the hex boxes, §6.8)
- **[layout]** With the license banner visible, MainLayout adds 38 px top padding (`MainLayout.vue:89-90`) while the KDS is `height: 100vh/100dvh` (`KDSPage.vue:429-430`), which should push the KDS footer below the fold. — Uncertain (not visually verified)
- **[theme]** The KDS "light" theme has no token overrides and inherits the global theme (`KDSPage.vue:439-509` define only dark/blue; global dark is `[data-theme='dark']`, `app.scss:169`). If the global theme is dark, KDS "light" renders dark. — Uncertain
- **[UX]** InternetWarningDialog shows "Asosiy kompyuter: <ip>" (`InternetWarningDialog.vue:36`), but it only opens on the main PC, where that IP is the loopback 127.0.0.1. — Verified
- **[UX]** The NetworkDiagnostics support bundle labels `navigator.onLine` as "Internet" (`NetworkDiagnostics.vue:504`, `:514`), although the app has a real internet probe and its own comments call `navigator.onLine` unreliable (`useNetworkStatus.ts:67-72`). — Verified
- **[weak check]** "Tekshirish" only opens a TCP connection to port 8000 (`NetworkDiagnostics.vue:392`), so any listener on 8000 reports "Server topildi" (server found). — Verified
- **[UX]** The update page's error-state "Qayta urinish" always calls `download()` (`UpdatePage.vue:159-162`), even when the error came from the update check. — Uncertain (depends on updater state handling, §3.8)

#### Main process

- **[broken]** Default receipt logo is very likely missing in installed builds: `useDefaultLogo` defaults to `true` (`settings-handler.ts:55`), but the lookup needs un-hashed `logo-black-default.png` etc. under `resources/` or `app.asar/assets` (`print-handler.ts:36-65`); the renderer never imports those files (only `logo.png` via `new URL`, which Vite renames with a hash) and `extraResources` ships only `report-bot-avatar.jpg` (`quasar.config.ts:222-227`). — Verified config; printed result not observed.
- **[broken]** Receipt font is fetched from Google Fonts on every print (`receipt-template.ts:360-362`). On this offline-LAN kiosk the print falls back to Arial (the "Hanken Grotesk" fallback is only bundled in the renderer), so receipts look different with and without internet, and every print waits for the font request with no explicit load timeout (`print-handler.ts:145, 170-179`; `html-to-image.ts:19-32`). — Verified (delay length Uncertain).
- **[half-built]** Only 80 mm paper exists (`print-handler.ts:133`, `receipt-template.ts:121, 130, 141`, `thermal-printer.ts:17`); `docs/overview.md:115-116` promises 58/80 mm. No cash-drawer kick, no kitchen/category tickets, no copies, no second printer. — Verified.
- **[half-built]** `reports:capture` kind `updated` is never sent (renderer only sends `created`, `paid`, `cancelled`: `CreateOrderPage.vue:756`, `PaymentConfirmationDialog.vue:950, 996`), so order-type changes / discount edits reach the archive only through the 10-minute reconcile. — Verified.
- **[broken]** Closing the cashier window while the customer display is open leaves the app running with no cashier window: `window-all-closed` does not fire, `second-instance` only focuses an existing `mainWindow` (it is `null` after `closed`), and only a monitor hot-plug or macOS `activate` recreates it (`electron-main.ts:40-45, 288-290, 378-379, 387-397`). Alt+F4 / the default menu's close accelerator can trigger this. — Verified code path.
- **[broken]** Unplugging the customer monitor does not close or move the fullscreen kiosk customer window (`electron-main.ts:281-299, 378-379`); Windows may move it onto the primary monitor on top of the POS. — Verified code; OS behaviour Uncertain.
- **[broken]** Tweak role is fixed at startup: `startServerIfMain()` and the 30 s pull are decided once (`tweaks-handler.ts:233-239, 307-311`). A fresh install defaults to `127.0.0.1` = "main PC" (`device-role.ts:13`), so a new till starts the :8770 server and, after the cashier enters the real server IP (renderer reload only, main keeps running), does not pull the real main PC's globals until the app restarts. Reporting handles this at runtime (`reporting-service.ts:422-426`); tweaks do not. — Verified.
- **[broken]** Daily Telegram report depends on a logged-in POS session on the main PC: all backend calls use the current cashier's `auth_token` (`reporting-service.ts:642-646`); at the default 03:10 nobody is usually logged in, so the report waits (retrying) until the next login (`telegram-report-bot.ts:879-894`). — Verified.
- **[half-built]** Orders stamped 03:00-06:59 Tashkent get no business date and are excluded from all reports (`report-store.ts:625-661`) — an intentional rule, but a silent gap for night shifts. — Verified.
- **[broken]** Operator link: no heartbeat (no ping/pong in `operator-handler.ts`), so a phone that leaves Wi-Fi stays "connected" with no `phone_gone`; the QR IP is the first non-internal IPv4 of any adapter, including VPN/virtual/APIPA adapters (`operator-handler.ts:33-40`). — Verified.
- **[broken]** LAN discovery assumes /24 networks (`system-handler.ts:98-103, 159`); a backend on a /16 or /23 network is not found. — Verified.
- **[broken]** Single instance: the second process only calls `app.quit()`, while all handler registration (`electron-main.ts:319-325`) and the `whenReady` block (`:348-380`) still run, so the duplicate may briefly start servers/timers (EADDRINUSE, operator retry loop). — Uncertain (depends on whether `ready` fires after `quit()` in Electron 39).
- **[broken]** Update state can regress from `downloaded` to `available` when the 6-hourly check fires after a download (`update-handler.ts:74-81, 142-151`); install is an NSIS wizard (`oneClick: false`, `quitAndInstall(false, true)`) that someone must click through on the kiosk. — Uncertain / Verified config.

### 6.2 Dead code

#### Cross-cutting

- **[dead code]** The `meta.requiresAdmin` branch of the router guard can never run, because no route sets it (`src/router/index.ts:56-66`; `src/router/routes.ts`). — Verified
- **[dead code]** The `roboto-font` Quasar extra is bundled but nothing uses Roboto. All typography is Hanken Grotesk (`quasar.config.ts:29`; `src/css/quasar.variables.scss:31`; `src/css/app.scss:224`). — Verified
- **[dead code]** `quasar.config.ts` still carries template config for the SSR, PWA, Cordova, Capacitor and BEX modes, none of which is ever built (`quasar.config.ts:122-168`, `:232-245`). — Verified

#### Cashier flow

- **[dead code]** `src/components/go-back/GoBackBtn.vue`, `src/components/EssentialLink.vue` (Quasar template leftover) and `src/components/models.ts` (`Todo`/`Meta` template types) have no importers — Verified (grep)
- **[dead code]** `buildReceipt()` and the ESC/POS constants in `src/utils/index.ts:5-148` are unused; only `formatPhoneNumber` from that file is imported (`OrdersPage.vue:224`, `IncomingCallDialog.vue:56`) — Verified
- **[dead code]** `src/components/virtual-keyboard/keyboardLayout.ts` has no importers — Verified
- **[dead code]** `endShift()` in `src/composables/useShift.ts:28-36` has no callers — Verified
- **[dead code]** CreateOrderPage: commented logo-loading block (`:489-502,517`); the `'SPACE'` branch of `onKeyPress` is unreachable and would append "space" after the blank (`:349-353`); `loadingCategories` is set but never rendered (`:390,464-473`); `activeItemIndex === null` check on a number (`:688`) — Verified
- **[dead code]** The `itemsCount` prop of PaymentConfirmationDialog is declared and passed but never used — `PaymentConfirmationDialog.vue:460`; `OrdersPage.vue:137`; `CreateOrderPage.vue:221` — Verified
- **[dead code]** `.offline-badge` styles are unused (`OrdersPage.vue:617-631`); the "To'langan" filter is commented out (`:329`) — Verified
- **[dead code]** PinPage `route.query` fallbacks (`PinPage.vue:136-154`) are unused (no caller passes a query); IndexPage mentions an "Administrator sifatida" link that does not exist (`IndexPage.vue:227-229`); `ApiCashier.is_manager/permissions` are unused (`:164-165`) — Verified
- **[dead code]** ReceiptItemDescriptionDialog's Cancel/Save buttons are commented out (`:13-16`) — Verified

#### Settings

- `src/components/TweakScopeToggle.vue`: no importers. Verified (grep).
- Unexposed IPC handlers `settings:get`, `settings:save`, `settings:reset` (`settings-handler.ts:180-199,294-305`). Verified.
- **`receipt.fontScale` is half-removed.** The UI control was deleted (`ReceiptSettings.vue:46-47`), but the value is still applied in the preview (`:322`) and in print (`receipt-template.ts:242`). An old stored value keeps scaling receipts with no visible control; only "Standartga qaytarish" plus Save resets it. Verified.
- **Dead CSS**:
  - `.size-options` / `.size-btn` (`ReceiptSettings.vue:686-713`)
  - `[data-part='status']` (`ReceiptSettings.vue:1220-1222`) and `--sz-status` (`receipt-template.ts:158`); `status` is not a resizable part
  - `.sidebar-item.disabled` styles (`SettingsLayout.vue:562-583`); entries are hidden, never disabled
  - Verified.
- **Stale comments and legacy fallbacks**:
  - RolesSettings says its banner "mirrors … CashBoxPage", a page that no longer exists (`RolesSettings.vue:3`).
  - The `/users` 404 banner is a legacy fallback (`UsersSettings.vue:21-32,347-351`).
  - The tweaks-handler header example key is `print.HALL.afterPayment`, but the real keys are `print.HALL.after` (`tweaks-handler.ts:4`).
  - The `useReceiptSizes` header says 6 parts; there are 7 (`useReceiptSizes.ts:3-4`).
  - Verified.
- **Keyboard padding without a keyboard.** With the virtual keyboard turned off, focusing any input still adds 280 px of bottom padding, because the class checks `keyboardVisible || numpadVisible`, not the enable flag (`SettingsLayout.vue:52` vs `:62,75`). Verified.

#### KDS, customer display, operator mode, network, licence, update

- **[dead code]** `src/boot/backend-listener.ts` subscribes to `backend-error`/`backend-log`, but nothing in `src-electron` sends those channels (only the preload listens, `electron-preload.ts:187-193`; the backend spawner is commented out, `electron-main.ts:155-183`). It also calls Quasar `Notify` (`backend-listener.ts:10`) while no Quasar plugins are installed (`quasar.config.ts:100-101`). — Verified
- **[dead code]** `src/pages/ErrorNotFound.vue` is not routed and there is no catch-all route (`src/router/routes.ts`), so an unknown hash renders a blank window with no way back in kiosk mode. — Verified (blank-screen behaviour inferred from vue-router: no match renders nothing)
- **[dead code]** `useOrderStream` returns `connected` (`useOrderStream.ts:44-45`, `:147`), but no caller reads it; no UI shows live/stream status. — Verified
- **[dead code]** Failure reason `'no-network'` is declared and checked (`useNetworkStatus.ts:28`, `:239`; `NetworkDiagnostics.vue:18`, `:322`; `IndexPage.vue:86`, `:101`) but never assigned anywhere. — Verified
- **[dead code]** `InternetWarningDialog` exposes `showNow()` (`InternetWarningDialog.vue:133-141`); MainLayout mounts it without a ref (`MainLayout.vue:14-18`). — Verified
- **[dead code]** `useLicenseStatus().isUnregistered` (`useLicenseStatus.ts:153`) has no consumer. — Verified

#### Main process

- **[dead code]** 7 IPC handlers unreachable from the renderer (not in the preload): `client-display:close` (`electron-main.ts:336`), `settings:get`, `settings:save`, `settings:reset` (`settings-handler.ts:180, 185, 294`), `print-preview`, `print-test-save`, `debug-logo-path` (`print-handler.ts:331, 368, 415`). `debug-logo-path` also uses `__dirname` (`:425-426`) in a main bundle that relies on `import.meta.url` (`electron-main.ts:22`, `report-store.ts:69`), so it would probably throw if called. — Verified (the `__dirname` failure: Uncertain, bundle format not checked; node_modules absent).
- **[dead code]** Preload API with no renderer caller: `electron.kv.clear`, `electron.system.openNetwork`, `electron.system.openPrinters` (grep of `src/`). `window.backend.onError/onLog` listen on `backend-error`/`backend-log` (`electron-preload.ts:187-193`) which nothing sends, so `src/boot/backend-listener.ts` never fires. — Verified.
- **[dead code]** Commented-out embedded Django launcher (`electron-main.ts:5, 23, 155-183, 349`) and commented debug logging (`print-handler.ts:29-33, 54-55`). — Verified.
- **[dead code]** `print-receipt` branch for `data.logoBase64` (`print-handler.ts:252-255`) and the `freeItems` ("Bepul") block (`receipt-template.ts:283-291`) are fed by no renderer caller (renderer logo code commented out at `CreateOrderPage.vue:489-517`; no `freeItems` anywhere in `src/`). — Verified.
- **[dead code]** Root `test-receipt.js` and `receipt-preview.html` are stale prototypes of an older receipt design, unused by the app. — Verified.
- **[dead code / half-built]** Operator call archive is write-only: records are saved (`operator-call-archive.ts:87-95`) but nothing reads, exports, uploads or prunes them; `docs/operator-link.md:95-97` claims Telegram reporting uses them, but no reporting code touches `operator-calls`. Files accumulate forever (one per call). — Verified.
- **[dead code]** `ReportStore.initialize()` is a no-op (`report-store.ts:120-123`). — Verified.

### 6.3 Duplicated logic

#### Cashier flow

- **[duplicate]** The receipt print payload is assembled by hand in five places with drifting fields: `CreateOrderPage.vue:504-518`, `PaymentConfirmationDialog.vue:869-882` and `:900-915`, `OrderInfoDialog.vue:243-252`, `useTelegramReceiptPrintJobs.ts:101-114`. The cashier-name fallback is repeated in four of them — Verified
- **[duplicate]** **Order-type picker ×3** with inconsistent error handling: `OrdersPage.vue:389-412` (console only), `PaymentConfirmationDialog.vue:15-35,508-523` (alert), `OrderInfoDialog.vue:12-32,297-312` (console only). **Courier picker ×2**: `PaymentConfirmationDialog.vue:37-73,525-567` and `OrderInfoDialog.vue:67-110,314-368` — Verified
- **[duplicate]** **Six numpad implementations and two QWERTYs:**
  - Numpads: `NumericKeyboard.vue`, `VirtualNumpad.vue`, PIN keypad (`PinPage.vue:38-61`), payment calculator (`PaymentConfirmationDialog.vue:250-263`), discount PIN pad (`:355-376`), shift-close pad (`ShiftCloseDialog.vue:48-53`).
  - QWERTYs: `VirtualKeyboard.vue` and the Create-order built-in keyboard (`CreateOrderPage.vue:174-200,339-354`), plus the unused `keyboardLayout.ts`.
  
  Verified
- **[duplicate]** The kv-synced singleton composable pattern is copy-pasted five times: `useOrderTypes.ts:36-48`, `usePaymentMethods.ts:70-81`, `usePaymentPrefs.ts:35-46`, `useDiscountPolicy.ts:26-37`, `useCategoryLayout.ts:17-28` — Verified
- **[duplicate]** `/clients/lookup` is called from both `OrderDetailsDialog.vue:288` and `src/stores/operator.ts:438`; `/auth-login` PIN verification exists in both `PinPage.vue:227` and `UpdatePage.vue:276` — Verified
- **[duplicate]** The full-screen dialog shell (fixed overlay + blur + 0 30px 80px shadow) is copy-pasted in PaymentConfirmationDialog, ShiftCloseDialog, OrderDetailsDialog, the ExpensesPage add form and the LogOutButton confirm — Verified

#### Settings

- **The receipt preview is a hand copy of the print template** ("Mirrors the print template"), so it can drift (`ReceiptSettings.vue:441-521` vs `src-electron/receipt-template.ts`). It already differs: it shows a text "LOGO" placeholder instead of the default logo image (`ReceiptSettings.vue:448`). Verified.
- **The settings type and defaults exist in four copies**: `src/types/settings.ts:3-100`, `src-electron/settings-handler.ts:8-92`, a `ReceiptSettings` copy in `src-electron/receipt-template.ts:29-44`, and display defaults in `ClientDisplayPage.vue:169-180`. Verified.
- **Colour and size helpers are duplicated.** `ClientDisplayPage.vue:188-268` re-implements `FONT_SIZE_MAP`, `isColorDark`, `lightenColor` and `darkenColor`, while the exports in `src/types/settings.ts:103-147` (`FONT_SIZE_MAP`, `darkenColor`) have no importers. Verified.
- **The scope pill is written three times.** `TweakScopeToggle.vue` exists but is unused; the same UI is coded inline in `PrintPolicyRow.vue:5-12` and `ReceiptSettings.vue:250-265`. Verified.
- **Two controls for the client-display auto-open toggle.** IndexPage saves immediately (`IndexPage.vue:304-330`); DisplaySettings saves on Save from the snapshot loaded at mount (`DisplaySettings.vue:27-31,721-737`), so a stale form can overwrite the other change. Verified.

#### KDS, customer display, operator mode, network, licence, update

- **[duplicate polling]** SSE and the 3 s polling always run together (`KDSPage.vue:399-412`, `ClientDisplayPage.vue:482-500`, `OrdersPage.vue:566-570`). Every event of any type, including `order.paid`, triggers a full refetch on top of the poll, and the payload is never used. This is by design (docs/kds-preparation.md:43-44), but it multiplies load. — Verified
- **[duplicate polling]** The customer-display window mounts MainLayout, so it runs its own `/healthz` (8 s), `ya.ru` (30 s) and licensing (30 s) loops, initializes the operator store and mounts the call and QR dialogs (`MainLayout.vue:14-44`, `:62-70`; `routes.ts:48-53`). A PC with a customer display runs two copies of every poller. — Verified

#### Main process

- **[duplicate]** Business-day / Tashkent date math implemented three times: `report-store.ts:631-661`, `telegram-report-bot.ts:138-186`, `reporting-service.ts:118-144`. — Verified.
- **[duplicate]** Logo-selection block copy-pasted four times (`print-handler.ts:244-255, 274-279, 336-341, 373-378`); sample receipt data three times (`:281-297, 343-355, 380-392`); logo search paths twice (`:36-65` vs `:421-430`). — Verified.
- **[duplicate]** Two local-IP heuristics: `lanIpv4()` (`operator-handler.ts:33-40`, keeps APIPA) vs `getLocalIPv4s()` (`system-handler.ts:88-108`, skips APIPA). Four different JSON-write helpers with different durability (`operator-call-archive.ts:10-25` fsync+rename, `report-config.ts:86-92` rename, `tweaks-handler.ts:59-65` and `settings-handler.ts:138-153` plain overwrite). — Verified.

### 6.4 Races

#### Cashier flow

- **[race]** **Stale order-list responses.** `fetchOrders` has no in-flight guard or sequence check, yet is fired by the 3 s poll, every SSE event and filter changes. A slow earlier response (for example, the previous filter) can overwrite a newer one, and requests overlap whenever the backend takes longer than 3 s (timeout is 10 s) — `OrdersPage.vue:457-480,495-498,547-571` — Verified
- **[race]** **Wrong order in the dialog.** Row tap has no guard: tapping two rows quickly opens the dialog with whichever detail response returns last, not necessarily the last row tapped — `OrdersPage.vue:346-361` — Verified
- **[race]** **Double printing.** Manual "Chek chiqarish" in the payment dialog has no in-flight guard (`void printReceipt` with no state), so a double tap prints twice — `PaymentConfirmationDialog.vue:864-883` — Verified. OrderInfoDialog does have a `printing` guard (`:230-259`)
- **[race]** **Silent server switch.** Silent localhost recovery overwrites the configured server IP with `127.0.0.1` whenever anything answers on local port 8000 after one connectivity failure, so a secondary till can be repointed without anyone noticing — `IndexPage.vue:92-122` — Verified (logic)

#### Main process

- **[race]** No print queue: simultaneous `print-receipt` calls (manual print + Telegram job poller every 5 s + auto-print after payment) each spawn their own offscreen window and their own TCP connection (`print-handler.ts:132-227`, `thermal-printer.ts:96-115`); many network printers accept one connection at a time. — Verified no serialisation; printer behaviour Uncertain.
- **[race]** The whole-store `kv:changed` broadcast replaces the renderer's hot cache (`kv-store.ts:65-72` -> `src/utils/storage.ts:39`); when two `write()`s are fired without awaiting, the broadcast for the first can briefly erase the second from the cache until its own broadcast arrives. — Uncertain (depends on callers awaiting writes; the callers are renderer composables).

### 6.5 Error handling that hides failures

#### Cashier flow

- **[hidden error]** The login picker shows "Foydalanuvchilar topilmadi … hisoblar hali yaratilmagan" (no accounts yet) for any `/cashiers` failure, including 5xx — `IndexPage.vue:240-242,436-443` — Verified
- **[hidden error]** PIN: every HTTP error (500, 503, 429…) is shown as "PIN noto'g'ri" (wrong PIN) — `PinPage.vue:260-265` — Verified
- **[hidden error]** Orders board: list errors are logged to the console only (a first-load failure shows "Buyurtmalar topilmadi"); detail-fetch failure makes the tap do nothing; inline type-change failure is silent — `OrdersPage.vue:474-477,489-491,409-411` — Verified
- **[hidden error]** Create order: a category failure leaves an empty chip row; a product failure shows "Mahsulot topilmadi" — `CreateOrderPage.vue:470-472,590-596` — Verified
- **[hidden error]** **Print failures are never shown to the cashier.** Results are logged or discarded: `CreateOrderPage.vue:520-528`; `PaymentConfirmationDialog.vue:869,900` (`void`, result ignored); `OrderInfoDialog.vue:253-256` — Verified
- **[hidden error]** **Shift start can fail silently.** `ensureShiftStarted` uses `validateStatus: () => true` and ignores the start result, so a failed shift start is invisible and the cashier works without a shift — `useShift.ts:14-25` — Verified
- **[hidden error]** **Instant-product list wiped on error.** `loadInstantProducts` uses VS, so a 401/5xx page is read as "no products" and overwrites the cached set with `[]`; every drinks-only order is then auto-printed — `useInstantProducts.ts:35-47` — Verified
- **[hidden error]** **Courier list stuck empty.** `loadCouriers` sets `loaded = true` even when both endpoints answered with errors, caching an empty "Kuryerlar yo'q" list for the whole app session (module singleton; only a thrown network error retries) — `useCouriers.ts:55-83` — Verified
- **[hidden error]** **Promo removal never checks the result.** `removePromo` ignores the server result and always resets the UI total to the original, so the UI and server can disagree on whether a promo is applied — `PaymentConfirmationDialog.vue:783-797` — Verified
- **[hidden error]** Expenses: non-401/403/404 load errors are logged to the console only (an empty list looks like "Xarajatlar yo'q"); `getCurrentShift` network failure shows "Ochiq smena yo'q" — `ExpensesPage.vue:270-289` — Verified

#### Settings

- **Load failures leave defaults in the form.** In Receipt, Printer and Display settings a failed load only logs to the console, so the form shows defaults, and pressing Save then overwrites the real file with them (`ReceiptSettings.vue:395-402`; `PrinterSettings.vue:253-261`; `DisplaySettings.vue:712-719`). Verified (only when the IPC call fails).
- **Roles load errors look like an empty list.** Any error other than 404 is only logged, and the page says "Hech qanday rol topilmadi." (No roles found) (`RolesSettings.vue:204-210,87`). Verified.
- **Backend messages are dropped.**
  - Categories show a generic toast on save failure (`CategoriesSettings.vue:340-342`).
  - Courier QR shows the axios message ("Request failed with status code …") instead of the backend's `message` (`CourierQrSettings.vue:190-193`), because `src/boot/axios.ts:142` rethrows the `AxiosError`.
  - Verified.
- **Test print persists unsaved edits.** It saves the form before printing, so pressing Test and then leaving without Save still keeps the changes (`PrinterSettings.vue:288`; `ReceiptSettings.vue:527`, where the save result is also ignored). Verified.
- **Native dialogs everywhere.** Results and confirmations use blocking native `alert()` / `confirm()`, inconsistent with the toasts used elsewhere (`ReceiptSettings.vue:410-417,533-539,553,569`; `PrinterSettings.vue:271-277,323`; `DisplaySettings.vue:614,621,727-733,740,762`; `RolesSettings.vue:157,240-243`; `TelegramReportsSettings.vue:535,569,598`). Verified.

#### Main process

- **[hidden error]** Non-atomic writes + silent fallback: `app-settings.json` (`settings-handler.ts:147`) and `tweaks*.json` (`tweaks-handler.ts:59-65`) are overwritten in place; a power cut mid-write gives invalid JSON, and on next start `loadSettings` / `readJson` silently return ALL defaults (`settings-handler.ts:131-135`, `tweaks-handler.ts:52-58`): printer IP, receipt branding and print policy reset with no warning. Tweak write failures are only logged, the IPC still returns success. — Verified.
- **[hidden error]** `kv-store.json` uses `clearInvalidConfig: true` (`kv-store.ts:24`): a corrupt file silently becomes empty, the till forgets its server IP and token and falls back to `127.0.0.1`, i.e. it silently turns itself into a "main PC" (tweak server, report archive). — Verified option; corruption itself unlikely with atomic writes.
- **[hidden error]** Print failures: `{success:false, error}` is ignored or only logged by most callers (`PaymentConfirmationDialog.vue:869, 900`; `CreateOrderPage.vue:521-528`; `OrderInfoDialog.vue:253-254`); `printer:list` returns `[]` on error (`print-handler.ts:324-327`); USB `success` means "spooled" only. — Verified.
- **[hidden error]** Telegram: if a command fails, the update offset still advances (`telegram-report-bot.ts:383-391`), so the owner silently gets no answer; reconcile failures are swallowed with `.catch(() => undefined)` (`reporting-service.ts:429, 436, 462, 742`) and are visible only as `lastError` in Settings. `fetchGlobalFromMain` swallows everything (`tweaks-handler.ts:206-208`) with no "out of sync" indicator. — Verified.
- **[hidden error]** No crash or hang handling and no persistent log (no `render-process-gone`, `unresponsive`, `uncaughtException`, no file logger; 34 `console.*` calls are invisible in a packaged kiosk). A renderer crash leaves a dead screen until restart; field diagnosis has no logs. — Verified (absence).

### 6.6 Security

#### Cashier flow

- **[security]** **Login-screen settings are open to anyone.** The gear on the login screen opens device settings with no PIN or role check: anyone at the till can repoint the backend IP, toggle the customer display and switch the on-screen keyboard (pre-login, so not even a session is needed) — `IndexPage.vue:397-399,448-537` — Verified
- **[security]** **Discount PIN is client-side only.** It is stored in plain text in kv `pos:discountPolicy` and compared in the renderer; the server receives only `discount_percent`, with no proof that a manager authorised it — `PaymentConfirmationDialog.vue:631-639`; `useDiscountPolicy.ts:18-20`; `paymentCheckout.ts:161-165` — Verified; whether the backend limits cashier discounts is Uncertain
- **[security]** **Backend HTML rendered with `v-html`.** The payment-method icon comes from the backend (`/payment-methods`, cached raw in kv) and is rendered with `v-html` in a renderer that has `webSecurity: false` and IPC bridges (kv incl. `auth_token`, printer, reports, tweaks) — `PaymentConfirmationDialog.vue:246`; `usePaymentMethods.ts:89-93` — Verified

#### Settings

- **Promo-code PIN stored in plaintext.** It sits in the machine-wide kv-store file and is broadcast with the whole store to every window, including the customer display (`useDiscountPolicy.ts:13-20,43-45`; `src-electron/kv-store.ts:65-70`). The policy is per PC, so each till can have a different PIN or permission. Verified (security).
- **[security]** The staff login QR is plain JSON, `{v:1, server, email, password, branch, mode}`, containing the email and the 4-digit PIN. The dialog also shows both as text. The PIN is the user's real login password, so a photo of the screen stays a working credential until the PIN is changed (`src/pages/settings/UsersSettings.vue:391-415`). — Verified

#### KDS, customer display, operator mode, network, licence, update

- **[security]** SSE auth puts the cashier's bearer token in the URL query (`useOrderStream.ts:56`), so it lands in backend and proxy access logs. — Verified
- **[security]** The update tech code `RF-UPDATE-2026` is hard-coded in the renderer bundle and compared client-side (`UpdatePage.vue:241`, `:265-266`); it is also printed in `docs/RELEASING.md`. The override key `pos:techSupportCode` has no writer UI. — Verified
- **[security/bug]** The manager check posts `/auth-login` through the shared axios instance (`UpdatePage.vue:276-279`). If the backend answers a wrong PIN with HTTP 401, the global interceptor (`src/boot/axios.ts:122-130`) deletes the current cashier's `auth_token`/`auth_user` and jumps to the picker. Each check may also open a backend session for the manager. — Uncertain (depends on the backend's wrong-PIN status and session model)

#### Main process

- **[security]** `webSecurity: false` on both windows (CORS workaround, `electron-main.ts:61-69, 100-102`) with no `will-navigate`/`will-redirect` guard anywhere in `src-electron/` (grep). If either window is ever navigated to a remote page, that page runs with the same-origin policy off AND the full preload bridge (kv incl. auth token, printing, tweaks, operator, reports). Only `window.open` is blocked (`:75, 136`). — Verified (absence of guard verified by grep; no current code path navigates away).
- **[security]** Unauthenticated LAN settings server on the main PC: `0.0.0.0:8770`, `Access-Control-Allow-Origin: *`, any GET dumps all global tweaks, any POST `{key, value, scope}` writes any key (path not even checked) (`tweaks-handler.ts:112-156`). Any device on the LAN, and any web page open in a browser on any LAN machine (CORS preflight is answered for `Content-Type`), can change print policy / receipt sizes on every till. — Verified.
- **[security]** Report relay `0.0.0.0:8771` has no authentication of its own: any `Bearer …` header + User-Agent is relayed to the backend and the response is written into the main PC's sales archive (`reporting-service.ts:752-786`). Impact is limited (backend validates the token, no data is returned to the caller). — Verified.
- **[security]** Operator link uses plain `ws://` with the never-rotating secret in the URL query (`operator-handler.ts:99-107, 257-266`; `docs/operator-link.md:15-21`). Anyone who sniffs the Wi-Fi or photographs the QR can connect forever and inject fake calls / read customer names pushed to phones (`:109-113, 123-128`). Token comparison is plain `===`. — Verified.
- **[security]** The backend bearer token is stored in plaintext JSON in the machine-wide `%PROGRAMDATA%\AlphaPOS\kv-store.json` (`kv-store.ts:21-25`, no `encryptionKey`), returned whole by `kv:getAll` and broadcast with the whole store to every window on every write (`kv-store.ts:65-72, 108-110`). Whether other local Windows accounts can read the file depends on ProgramData ACL inheritance. — Verified (ACL readability Uncertain).
- **[security]** No main-side allowlist or validation: the renderer (either window) can `kv:set/delete/clear` any key, set any tweak, save arbitrary settings objects (`kv-store.ts:86-105`, `tweaks-handler.ts:246-268`, `settings-handler.ts:207-291`). — Verified (acceptable only while the renderer is fully trusted).
- **[security]** Update gate exists only in the UI: `updater:download` / `updater:install` have no check (`update-handler.ts:120-138`); the UI gate accepts a hard-coded default tech code `RF-UPDATE-2026` that is also printed in the docs (`src/pages/UpdatePage.vue:241`, `docs/RELEASING.md:43-46`). The NSIS installer is unsigned and no signing is configured (`quasar.config.ts:211-221`, `docs/RELEASING.md:51-52`), so electron-updater has no publisher signature to verify; trust rests entirely on the public GitHub release repo. — Verified config (signature-check consequence per electron-updater behaviour: Uncertain).
- **[security]** Receipt HTML escaping is partial: `esc()` does not escape quotes (`receipt-template.ts:96-98`); `logoBase64` and `qrImageBase64` go unescaped into `src="…"` (`:247, 328`); `displayId`, `quantity`, `discountPercent` are interpolated without escaping (`:277, 300, 370, 390`). Inputs come from the renderer/settings, so risk is low. — Verified.
- **[security/reliability]** Telegram token is encrypted with `safeStorage` (`report-config.ts:101-127`) whose key lives in the per-user Electron profile, while the config file itself is machine-wide and survives reinstall. After a profile reset or under another Windows account `getToken()` silently returns `null` and the bot just shows "not configured". — Verified code; consequence Uncertain.
- **[kiosk]** No `Menu.setApplicationMenu(null)`, DevTools not disabled, no key filtering (grep), so Electron's default menu accelerators (reload, DevTools, close window) stay available on any till with a keyboard. — Verified code; accelerator availability in kiosk mode per Electron defaults.

### 6.7 Performance hazards on 2–4 GB RAM Windows PCs

#### Cashier flow

- **[perf]** **Full-screen `backdrop-filter: blur()` overlays** on every major dialog, plus huge `box-shadow: 0 30px 80px`:
  - `PaymentConfirmationDialog.vue:1018-1019` (6 px) and a nested `:1436` (3 px PIN pad)
  - `ShiftCloseDialog.vue:176`
  - `OrderDetailsDialog.vue:480`
  - `ExpensesPage.vue:623`
  - `LogOutButton.vue:127`
  - `IndexPage.vue:919`
  
  Shadows: `PaymentConfirmationDialog.vue:1036`, `ShiftCloseDialog.vue:184`, `OrderDetailsDialog.vue:495`, `ExpensesPage.vue:627` — Verified
- **[perf]** **Infinite update-pill animation.** The "Yangilanish mavjud" pill animates `box-shadow` forever while an update is pending, forcing continuous repaints of the Orders screen — `OrdersPage.vue:984-993` — Verified
- **[perf]** **Product-grid transitions.** `<TransitionGroup>` wraps the product grid (up to 100+ buttons, `transition: all` enter + move FLIP) and re-runs on every category switch or search keystroke result; the receipt list is also a TransitionGroup — `CreateOrderPage.vue:134-152,13-41`; CSS `:1442-1483` — Verified
- **[perf]** **Order list churn.** The whole list is replaced with new objects every 3 s and on every SSE event (no debounce, no diffing, no virtualization), with up to 100 rows each re-running `toLocaleTimeString` — `OrdersPage.vue:414-434,473,539-571` — Verified
- **[perf]** **kv broadcast ripple.** Each kv write anywhere broadcasts the full store; five composables then rebuild and replace their refs regardless of which key changed, re-rendering every consumer (payment methods, labels, prefs…) — `useOrderTypes.ts:44-46`, `usePaymentMethods.ts:77-79`, `usePaymentPrefs.ts:42-44`, `useDiscountPolicy.ts:33-35`, `useCategoryLayout.ts:24-26` — Verified (pattern); real cost Uncertain
- **[perf]** **Huge single components.** `PaymentConfirmationDialog.vue` is 1841 lines (payment + discount + promo + PIN + type + courier + print); `CreateOrderPage.vue` is 1484 lines — Verified
- **[perf/leak]** **Clock interval leak.** `AppClock` leaks a 1 s interval if unmounted within the first second (the alignment `setTimeout` is not tracked), for example on a quick tap of "+ Buyurtma yaratish" right after the Orders board mounts — `AppClock.vue:51-63` — Verified
- **[perf]** **Login-time product scan.** Every login on every PC pages the whole menu sequentially (up to 50 × `/products?per_page=100`) — `useInstantProducts.ts:35-45` — Verified
- **[perf]** **Unbounded product cache.** The Create-order view cache keeps one product array per search prefix typed (`q:c`, `q:co`, …) for the whole visit — `CreateOrderPage.vue:549,589` — Verified (minor)
- **[perf]** **Telegram claim polling.** The claim loop POSTs every 5 s from every till sitting on the Orders board, even when there are no Telegram orders — `useTelegramReceiptPrintJobs.ts:43,141` — Verified (minor)

#### Settings

- **Logos are stored as unresized base64 data URLs** in `app-settings.json`: up to a 2 MB file (≈2.7 MB of text) for the receipt and 1 MB for the display (`ReceiptSettings.vue:552-561`; `DisplaySettings.vue:613-622`).
  - The receipt preview rebuilds its whole `v-html` string, with the logo data URL inline, on **every keystroke** in any field (deep watch, `ReceiptSettings.vue:357-363,449,276`). That re-parses and re-decodes the image each time.
  - The display logo travels in every `saveDisplay` and `display-settings-updated` broadcast.
  - Verified; magnitude uncertain.
- **The receipt size slider writes on every step.** It is bound straight to a global tweak with no debounce (`ReceiptSettings.vue:239-246,332-337`). Per QSlider step: an IPC call, a synchronous `fs.writeFileSync` of `tweaks.global.json`, and a broadcast to all windows (`tweaks-handler.ts:101-107`). On a secondary PC it is also an HTTP POST to the main PC (`:211-228`). That can be up to about 28 writes per drag. Verified (code); continuous update events are Quasar's documented QSlider behaviour.
- **Large unvirtualized lists with no search.** Products renders up to 500 cards (`ProductsSettings.vue:56-70`). Users and Categories are grids of up to 100. Verified.
- **CSS costs are low here.** The only blur is the drawer backdrop below 1024 px (`SettingsLayout.vue:483-489`). Moderate static shadows (`ReceiptSettings.vue:979`; `DisplaySettings.vue:1196`; `CourierQrSettings.vue:261`; `UsersSettings.vue:1272`) and widespread `transition: all` are minor. Verified.

#### KDS, customer display, operator mode, network, licence, update

- **[perf]** KDS re-render storm: every 3 s poll builds brand-new order and item objects for the whole board (`useKdsOrders.ts:96-112`), so every `OrderCard` re-renders. Each PREPARING card also runs its own 1 s interval (`OrderCard.vue:142-148`) whose computed recomputes `getKdsPreparation`, with NFKD normalization and regexes for every item every second (`kdsPreparation.ts:92-101`, `:150-157`). There is no virtualization (`KDSPage.vue:10-23`). With 30 tickets that is about 30 timer callbacks per second plus a full board diff every 3 s. — Verified (cost on target hardware not measured)
- **[perf/load]** The KDS READY tab pages through every READY order (`while (true)` loop, `useKdsOrders.ts:90-111`) on every 3 s poll and every SSE event. If the backend does not limit `/orders` to the current day or shift, the cost grows with history. — Uncertain (backend scoping is not visible in this repo)
- **[perf CSS]** Full-screen `backdrop-filter: blur()` overlays: `OperatorQrDialog.vue:41`, `IncomingCallDialog.vue:90`, `InternetWarningDialog.vue:150-151` (with an animated backdrop-filter transition `:252-257`), `LicenseBlockedScreen.vue:251-252` (blur 10 px, transition `:420-425`). Blurring a full-screen page is expensive on weak integrated GPUs. — Verified (impact not profiled)
- **[perf CSS]** Customer display: every number box has `box-shadow: 0 10px 40px` (`ClientDisplayPage.vue:727`, `:733`) and `transition: all 0.3s` (`:722`). New-ready boxes animate box-shadow and scale (`:740-749`). The takeover uses a 20 rem number with a `0 20px 60px` text-shadow and an infinite pulse (`:849-856`), plus an infinitely scaling 150 % x 150 % radial-gradient layer (`:921-939`). The flip clock animates every second (`:37-67`, `:641-669`). — Verified
- **[memory]** KDS `telegramOriginByOrderId` is never pruned during a long session (`KDSPage.vue:242`). Entries are tiny. — Verified (minor)

#### Main process

- **[perf]** Every print creates a new offscreen BrowserWindow (a full renderer process) (`print-handler.ts:138-143`, `html-to-image.ts:9-16`); the network path then waits a fixed 200 ms, captures, and converts the bitmap on the MAIN thread with Jimp and a per-pixel `getPixelColor`/`intToRGBA` loop that allocates an object per pixel (`thermal-printer.ts:14-52`), blocking all IPC (kv, operator events, other prints) while it runs. — Verified code; timings Uncertain.
- **[perf]** Synchronous SQLite (`node:sqlite` `DatabaseSync`) on the main thread for every upsert, report query and the 5-second status poll (`report-store.ts:68-80, 138-253, 401-524`); `node:sqlite` is still experimental in Node 22. — Verified sync API (experimental status Uncertain).
- **[perf]** While Settings → Telegram is open on the main PC, `reports:status` runs every 5 s (`TelegramReportsSettings.vue:654`) and each call re-reads and parses the entire response-time CSV (up to 5 MB) and sorts all durations (`reporting-service.ts:484-488` -> `backend-performance-log.ts:112-152, 193-195`), plus SQLite counts and three `statSync`. — Verified.
- **[perf]** Secondary PCs broadcast `tweaks:changed` to every window every 30 s even when nothing changed (no version compare, `tweaks-handler.ts:200-205`), causing periodic reactive updates in all windows. — Verified.
- **[perf]** Each print with the default-logo setting runs ~24 synchronous `existsSync` probes with console output (`print-handler.ts:67-81`); when a logo file is found (dev), a 0.5-1.4 MB PNG is read and base64-encoded synchronously per print and pushed through `encodeURIComponent` into a multi-MB `data:` URL (`print-handler.ts:95-101`, `html-to-image.ts:19`). — Verified (file sizes from `src/assets`).
- **[perf]** Unbounded local growth: SQLite archive has no retention (`report-store.ts`), call archive writes one file per call forever (`operator-call-archive.ts:76-95`), outbox retries failing orders forever (`report-outbox.ts:174-190`). — Verified.

### 6.8 Data and validation

#### Settings

- **No pagination.** Lists are silently capped: categories at 100, products at 500, users at 100. The pagination fields are typed but unused (`CategoriesSettings.vue:264-266`; `ProductsSettings.vue:254-256,333-336`; `UsersSettings.vue:308-312,486-489`). With more than 100 categories, a reorder would also send a partial list. Verified; impact depends on data size.
- **Hex colour text boxes are not validated** (`DisplaySettings.vue:231-237,308-314,357-363`; `CategoriesSettings.vue:124-130`). A bad value such as "#12" is saved, and `lightenColor` returns `#NaNNaNNaN` (`src/types/settings.ts:122-133`), which breaks the client-display colours. Verified.
- **Inconsistent "no colour" payloads.** A category with no colour is saved as `colors: ['']` (`CategoriesSettings.vue:104,319-322`), while products send `[]` (`ProductsSettings.vue:416-420`). Verified.
- **Reorder fires on every drop.** It runs even when nothing moved, and the whole card is the drag handle, so on touch, accidental drags send reorder requests (`CategoriesSettings.vue:46-50,378-405`). Verified.
- **Products can't be free or fractional.** Price must be > 0 and is integer-parsed (`ProductsSettings.vue:306-312,320-328`). Verified.
- **Order-type labels are per PC** (`useOrderTypes.ts:27-28`), although the page says the change applies "hamma joyda" (everywhere), including the KDS (`OrderTypesSettings.vue:5-8`). KDS and receipts on other PCs keep the old labels. Verified.
- **Default "standard" ready colour mismatch.** The "Yashil (standart)" preset is `#16a34a`, but the real default is `#15935a`, so after a reset no preset is highlighted (`DisplaySettings.vue:674`; `src/types/settings.ts:91`). The ready-colour hex placeholder shows the brand default `#3a5bdb` (`DisplaySettings.vue:312`). Verified (minor).
- **Printer info text contradicts the USB option.** The panel says the printer must be networked (`PrinterSettings.vue:147-150`) while USB/Windows mode exists. Verified (minor).
- **Courier QR stays on screen after `expires_at`** (`CourierQrSettings.vue:69-85`). Verified (minor).

### 6.9 Documentation drift and stale comments

#### KDS, customer display, operator mode, network, licence, update

- **[stale comment]** `MainLayout.vue:20-27` says the license screen contains "the setup wizard … to register the install"; the component is info-only and makes no licensing POSTs (`LicenseBlockedScreen.vue:2-8`). — Verified
- **[stale comment]** `KDSPage.vue:7-9` says tickets read newest->oldest; the code sorts oldest first (`useKdsOrders.ts:112`). — Verified
- **[stale docs]** `OPERATOR_MODE.md:9`, `:14`, `:27`, `:60` describe a raw `ws://…?token` QR, lookups through `/orders` with `per_page: 200`, and silent auto-fill of the caller number on create-order. The code uses a JSON pairing payload (`operator.ts:221`), `/clients/lookup` (`operator.ts:50`) and never auto-fills (`operator.ts:338-340`; `CreateOrderPage.vue:811-814`). `docs/overview.md:102` lists a `cash-box` route that does not exist, and `:123-124` says push (SSE) is a future item, but `useOrderStream` exists. — Verified

#### Main process

- `docs/overview.md` says kv/settings live in `<userData>` (`:56-57, 108`) — now `%PROGRAMDATA%\AlphaPOS`; promises 58/80 mm paper (`:115-116`); mentions `requiresAdmin` and a `cash-box` route (`:95-103`) — routes use `meta.permissions` and there is no cash-box route. `OPERATOR_MODE.md` describes the original protocol (`/orders` lookup, `start()` returning `{url}`); code now uses `/clients/lookup`, protocol 3, status + pairing. `tweaks-handler.ts:4` names a key `print.HALL.afterPayment`; real keys are `print.HALL.before/after` (`usePrintPolicy.ts:28-29`). — Verified.

## 7. Customization today

### 7.0 At a glance

| Area | The owner can change today | Stored | Hard-coded |
|---|---|---|---|
| Order types | the three labels | kv, per PC | the set HALL / PICKUP / DELIVERY; default HALL |
| Order-entry grid | category bar as one scrolling row or wrapped; tile colour comes from the backend | kv per PC; backend | 3 text tiles per row; no images, tile size, density or sort options; Latin-only built-in keyboard |
| Catalogue | category name, colour and order (drag); product name, integer price, category, colour | backend | no images, modifiers, status, or `is_instant` editing |
| Payment methods | label, colour, icon, order and active flag (from the backend); button layout grid or vertical; quick amounts | backend; kv per PC | UZCARD + HUMO always merged into "Karta" (Card) and recorded as HUMO; change only in cash |
| Discounts | whether cashiers may discount, and the 4-digit PIN; managers always may | kv per PC | 0–100 %, a quick 10 % button, no per-role cap; promo codes are defined on the backend |
| Receipt | logo, thank-you text, feedback phone, extra footer, QR (link, caption, handle); per-part text size 60–200 % | `app-settings.json` per PC; tweaks (global) | section order and layout; 80 mm only; font; "so'm"; no item notes, payment lines or change |
| Printing | network ESC/POS `ip:port` or a Windows printer; auto-print before or after payment per order type | per PC; tweaks (global) | one printer per PC; no kitchen or bar tickets, copies or cash-drawer kick; instant-only orders never auto-print |
| Customer display | auto-open; company name; title size (4 steps); logo; brand, ready and header colours | `app-settings.json` per PC | two-column number board, texts, chime, 2 s takeover; no cart view, ads or slides |
| KDS | columns (3–6 or auto), mute, theme (light / dark / blue) | kv per PC | 3 s poll, beep, oldest-first sort, preparation targets keyed on product names, green/amber/red thresholds; no station routing |
| Look and feel | light or dark theme | kv per PC | indigo palette, fonts, sizes; owner colours apply only to the customer display |
| Language | — | — | Uzbek only, no i18n layer; +998 phone format; "so'm" with space separators |
| Staff | users (manager, cashier, waiter), 4-digit PINs, login QRs, couriers, role permissions | backend | CHEF cannot be created; the role editor has little effect inside the POS (§6.1) |
| Telegram reports | bot token, owner pairing, daily report on/off and time, backend timing log | main PC | business day 07:00–03:00 Asia/Tashkent; Uzbek message texts |
| Device | server IP, on-screen keyboard on/off, customer display auto-open (login screen, open to anyone) | kv, localStorage, settings file | support phone and tech code (kv keys with no UI) |

### 7.1 What the owner can configure today, in detail

- **Receipt content** (per PC, `app-settings.json` → `receipt`):
  - standard or custom logo (PNG/JPG, 2 MB or less)
  - thank-you text, on/off
  - feedback phone title and number, on/off
  - extra multi-line footer text (Instagram, address), on/off
  - QR on/off, with link, caption and handle (the QR image is generated automatically)
- **Receipt sizes** (tweaks, global by default): font multiplier 60–200 % for 7 parts (meta, delivery, items, total, grand, orderno, footer), set by tapping the preview.
- **Printer** (per PC): network ESC/POS `ip:port`, or a Windows printer by name (or the OS default); test print.
- **Print policy** (tweaks, global by default): per order type (HALL / PICKUP / DELIVERY), print before payment (at creation) or after payment, each switchable between this PC and all PCs.
- **Customer display** (per PC, `app-settings.json` → `display`):
  - auto-open on the second monitor
  - company name (30 characters or less) and title size (4 steps)
  - logo (1 MB or less; also shown on the login picker)
  - brand colour (gradient and tints derived automatically), "ready" colour, header text colour; each via presets, colour picker or hex
- **Create-order page**: category bar layout, single scrolling row or wrapped rows (kv `pos:categoryLayout`, per PC).
- **Payment screen**: methods layout grid or vertical; the list of quick-amount buttons (kv `pos:paymentPrefs`, per PC).
- **Order types**: rename the three labels (kv `pos:orderTypeLabels`, per PC); also used on receipts.
- **Promo codes**: whether cashiers may apply them, and a 4-digit authorizing PIN (kv `pos:discountPolicy`, per PC). Managers always can.
- **Catalogue (backend)**:
  - Categories: name, colour, and order by drag and drop.
  - Products: name, integer price, category, colour.
- **Staff (backend)**:
  - Users: first and last name, role (Manager / Cashier / Waiter), email (managers), 4-digit PIN, and a login QR for the waiter/cashier mobile app.
  - Couriers: create an account and issue one-time login QRs.
  - Role permission matrix (admin only; limited effect, see section 6).
- **Telegram (main PC)**: bot token, owner pairing, daily report on/off and time (03:00 or later, Asia/Tashkent), backend timing log on/off with a send-to-Telegram button.
- **Elsewhere (login-screen settings modal, §1.2)**: server IP, virtual keyboard on/off, client-display toggle. Light/dark theme comes from `ThemeToggleButton` (§1.5).
- **KDS, configurable per PC (kv):** columns 3-6/auto, mute, theme light/dark/blue (`KDSPage.vue:140-186`). Order-type pill text comes from the configurable order-type labels (`useOrderTypes().labelFor`, `OrderCard.vue:108-109`).
- **Customer display, configurable (settings JSON via Display settings):** company name, logo (base64), title size (4 steps), brand colour, ready colour, header text colour, live-updated (`ClientDisplayPage.vue:168-193`, `:308-321`); auto-open on the second monitor (`clientDisplayEnabled`, main process).

### 7.2 What is hard-coded, in detail

- **Language**: Uzbek only. Every string is inline; there is no i18n layer, e.g. the sidebar labels at `SettingsLayout.vue:129-142`.
- **Order types**: fixed to HALL / PICKUP / DELIVERY; they cannot be added, disabled or reordered (`useOrderTypes.ts:19`; `usePrintPolicy.ts:13`).
- **Receipt layout**:
  - Section order and markup: logo, meta, delivery block, items, totals, QR, order-number block, footer (`src-electron/receipt-template.ts`; mirrored in `ReceiptSettings.vue:485-520`).
  - 80 mm paper and 576 px raster width (`print-handler.ts:133`; `html-to-image.ts:10`; `receipt-template.ts:121-141`).
  - The currency suffix "so'm" and the "BUYURTMA RAQAMI" (Order number) block.
- **Printing model**:
  - One printer per PC (`src/types/settings.ts:34-39`).
  - No kitchen or bar tickets, no category-to-printer routing, no copies count.
  - All-instant orders (drinks / ready-made) never auto-print (`PrinterSettings.vue:107-111`; flag `is_instant` is backend-only).
- **Payment methods**: come from the backend `/payment-methods` with no POS editor. UZCARD and HUMO are force-merged into one "Karta" button recorded as HUMO (`src/composables/usePaymentMethods.ts:44-46`).
- **Product grid on Create Order**: no settings for columns, tile size, images or sort. Tile colour is the backend `colors[0]`; category order is the backend `sort_order`.
- **Client display layout**: the "JARAYONDA" (In progress) / "TAYYOR" (Ready) columns, standby screen texts and derived tints (`ClientDisplayPage.vue`; `src/types/settings.ts:150-167`).
- **Restaurant-specific defaults baked into code**: "SMART FOOD", "+998 90 205 50 80", "@smartfood_bot", "XARIDINGIZ UCHUN RAHMAT!" (`src/types/settings.ts:61-94`); printer `192.168.123.100:9100` (`:79-84`).
- **Colour preset lists**: `DisplaySettings.vue:652-694`; `CategoriesSettings.vue:241-258`; `ProductsSettings.vue:268-272`.
- **Rules and limits**:
  - Business day ends at 03:00, default report time 03:10, time zone Asia/Tashkent (`TelegramReportsSettings.vue:237,248-263,638`).
  - PIN length 4 for users and promo codes (`UsersSettings.vue:425-433`; `DiscountSettings.vue:90-96`).
  - Courier phones are +998 with 9 digits (`CourierQrSettings.vue:46,138-142,180`).
  - Login-QR payload format and the branch fallback `'main'` (`UsersSettings.vue:404-411`).
  - Field lengths: company name 30, order-type label 24, category name 50, product name 100, user names 50.
- **Not editable in the POS at all**: product images, descriptions, status, `is_instant`, modifiers; category status and description; user status and branch; discount or promo-code definitions (backend).

#### Cashier screens (in addition to the list above)

- **Layout**: receipt column fixed at 360 px (`CreateOrderPage.vue:839`); product grid fixed at 3 text-only tiles per row, no images, no size or density options (`CreateOrderPage.vue:1268-1283`); orders table columns are fixed widths (`OrdersPage.vue:717,732`).
- **Orders board**: filter set and status labels (`OrdersPage.vue:324-338`); 100-row cap (`:469`); poll intervals 3 s / 5 s / 15 s (`OrdersPage.vue:539`; `useTelegramReceiptPrintJobs.ts:43-44`).
- **Payment rules**:
  - "Karta" bucket = HUMO (`usePaymentMethods.ts:44-46`).
  - Change only in cash (`paymentCheckout.ts:156-159`).
  - Max 9-digit amount (`PaymentConfirmationDialog.vue:731`) / 999,999,999 (`paymentCheckout.ts:8`).
  - Quick "10%" discount button (`:136,640-646`).
  - 0–100 % clamp, with no per-role maximum (`:655,683-686`).
  - Manager-only cancel (`:293-302`).
  - Creator-only payment (`:853-856`).
- **Locale**: Uzbek-only UI strings with no i18n layer; currency "so'm" with space thousands separator (`src/utils/formatPrice.ts:1-12`); Uzbek-only phone format +998 + 9 digits (`src/utils/phone.ts:1-33`).
- **Other fixed values**: one note template, "O'zi olib ketish" (`OrderDetailsDialog.vue:370`); the Create-order on-screen keyboard is Latin QWERTY only (`CreateOrderPage.vue:339-343`); placeholder support phone (`IndexPage.vue:33`); expenses are cash-only from the current shift (`ExpensesPage.vue:49,242`).
- **Receipt content from the cashier side**: fixed field set with no item notes, customer name, payment breakdown or change (see §3.2 and §3.11).

#### KDS, customer display, operator, network, global look

- **KDS, hard-coded:** poll interval 3 s (`KDSPage.vue:371`); beep 880 Hz/0.25 s (`:326-333`); oldest-first sort (`useKdsOrders.ts:112`); only PREPARING/READY tabs; the preparation-target table keyed on this restaurant's product names (`kdsPreparation.ts:50-90`) and the green/amber/red thresholds of 100 %/150 % (`:144-146`); Uzbek-only strings. There is no kitchen-station or category routing: every item of every order shows on every KDS (`product__category__*` is typed in `types/kds.ts` but unused).
- **Customer display, hard-coded:** two-column number-board layout, labels, default name "SMART FOOD" (`ClientDisplayPage.vue:179`), bundled logo, `notifier.wav`, 2 s takeover + 1 s gap, 3 s poll, Uzbek month and day names (`ClientDisplayPage.vue:331-354`); no ads/slides, no cart or total view, no number of visible tickets limit.
- **Operator, configurable:** on/off per PC and pairing QR. **Hard-coded:** 650 ms hold, 5 min lookup TTL, 10 min/5 recent calls, popup-vs-banner rules (`operatorCalls.ts:122-135`), Uzbek-only phone normalization.
- **Network/license/update, configurable:** `pos:techSupportCode`, `pos:supportPhone` (kv only, no UI). **Hard-coded:** probe URL `https://ya.ru/favicon.ico`, 8 s/30 s/30 s intervals, 4 s timeouts, latency thresholds 80/300 ms, the tech-code fallback, the "RetailFlow" support name in the update warning (`UpdatePage.vue:25`).
- **Global look (`src/css/app.scss`):** one `:root` token palette (indigo `--primary #3a5bdb`, Hanken Grotesk / JetBrains Mono, radii, spacing, type scale, touch sizes 48/56 px) with legacy aliases (`--brand`, `--ink`, `--line`, `--kds-*`…) (`:9-163`), a `[data-theme='dark']` override of the base colours (`:169-210`), mono tabular figures for price/total/timer/id classes (`:230-243`), and shared primitives `.app-card`, `.chip--paid/unpaid/cancel/prep/ready`, `.segmented/.seg` (`:255-291`). Quasar `$primary` etc. are set to the same palette (`src/css/quasar.variables.scss:19-31`). Only light/dark is selectable for the main UI; nothing writes brand tokens at runtime (no `setProperty('--…')` anywhere in `src`), so owner brand colours apply only to the customer display.
- **Global CSS cost:** `app.scss` itself is cheap (small shadow tokens, no blur or animation). The expensive effects are all in component styles (see defects).

## Appendix A. Existing tests worth porting

`tests/unit/` has 22 pure-logic Vitest specs and no component tests:

- **Orders and payment:** `backendOrderMapper`, `paymentCheckout`, `printPolicy`, `usePermissions`, `customerHistory`, `formatPrice`, `phone`
- **Kitchen:** `kdsPreparation`, `useKdsOrders`
- **Operator link:** `operatorCalls`, `operatorLink`, `operatorProtocol`, `operatorStore`
- **Reporting:** `reportAccess`, `reportConfig`, `reportingService`, `reportOutbox`, `reportStore`, `backendPerformanceLog`, `telegramApi`, `telegramReportBot`, `telegramReportFormat`

They describe intended behaviour (idempotent payment, print policy, preparation targets, the operator protocol, report business-day rules) and are the cheapest spec to carry over.

CI (`.github/workflows/ci.yml`) runs lint, `vue-tsc`, these tests and an Electron build smoke on `windows-latest`. Releases are built by `.github/workflows/release.yml` on a `v*` tag (§3.8).

## Appendix B. Status of the repo notes after checking them against the code

| Note | Status |
|---|---|
| `review-smart-pos-frontend.md` (completed 2026-05-03) | Partly stale. It still describes `meta.requiresAdmin`, a `CashBoxPage` and route `/cash-box`, a `PinPage.tryOfflineLogin` fallback, a generic IPC passthrough, and push as "out of scope". In the code: routes use `meta.permissions`; `ExpensesPage` replaced the cash box; no offline login exists; the preload is channel-specific; and an SSE stream exists. Its Q8 (router guard) and Q9 (IPC allowlist) fixes are in place. |
| `OPERATOR_MODE.md` | Describes the first protocol (raw `ws://` QR, lookup through `/orders`, silent auto-fill). The code follows `docs/operator-link.md` and protocol 3 (§3.5). |
| `docs/overview.md` | Stale on storage paths (now `%PROGRAMDATA%\AlphaPOS`), 58 mm paper (only 80 mm exists), the cash-box route and `requiresAdmin`, and "push is future" (§6.9). |
| `docs/backend-requirements.md` | Order shape, status spellings (`CANCELLED`) and core endpoints match §2. It omits newer endpoints (cashbox, couriers, print jobs, client lookup, licensing, `/orders/{id}/items/*`). |
| `MONEY_SHIFT_SPEC.md` | The blind per-method shift close exists. The post-close summary, live per-method totals and shift notes do not (§6.1). |
| `BACKEND_TODO.md`, `BACKEND_TODO_DELIVERY.md`, `BACKEND_TASKS.md` | They list backend features with no UI: `PATCH /orders/{id}/details` (edit after creation), adding items to an existing order, unpay/refund. They also note the cashbox category 403 for cashiers (§6.1, Uncertain). |
| `AUDIT_REPORT.md` | From April; not used. |
