# Smart POS till API map

What the till backend serves to a cashier client, and how much of it the current Smart POS client uses.

**Sources (read-only):**
- Backend: `~/Projects/Alpha-Pos-Split/alpha_pos_local-release-smart-coin`, branch `release/desktop-smart-coin` @ `82307b3`. `desktop/version.py` still says `1.0.47`; the Smart Coin doc says it ships as 1.0.48.
- Shared core (submodule): `alpha_pos_core` @ `0c6a326`.
- Cloud, for Smart Coin only: `~/Projects/Alpha-Pos-Split/alpha_pos_server`, branch `feature/smart-coin` @ `995ee05`.
- Client: `~/Projects/otabek-smart-pos` @ `87902cc` (v0.0.17).

Paths below are relative to the backend worktree, unless they start with `alpha_pos_core/`, the cloud repo, or the client.

---

## 1. How the client talks to the till

### 1.1 Process, base URL, port
- The AlphaPOS desktop app runs Django under embedded Uvicorn. Plain HTTP goes through a bounded 32-thread WSGI pool, and WebSockets go through Channels with an `InMemoryChannelLayer`, all in one process (`config/asgi.py`).
- It listens on **`0.0.0.0:8000`**; env `PORT` can override it (`desktop/server_manager.py:108-109`, `:594`). Any LAN PC can reach it, and there is no TLS.
- **Cashier routes sit at the root with no `/api/` prefix**: `/auth-login`, `/orders/…`, `/coins/member`. The other apps are under `/api/<app>/`.
- **Trailing slashes matter:**
  - Cashier routes have **no** trailing slash.
  - Cashbox, couriers-rider and QR routes **end with** `/`.
  - `PATCH /orders/<id>/status` (no slash) is the cashier route. `POST /orders/<id>/status/` (slash) is the courier app's route. They are different views.
  - Django cannot redirect a POST to fix a missing slash.
- The desktop shell also runs a control panel on `127.0.0.1:8765` (`desktop/control_server.py`). It is token-protected, loopback-only and for the operator; it is not for the cashier client.

### 1.2 Authentication
| Item | Behaviour | Source |
|---|---|---|
| Login picker | `GET /cashiers` is public. It lists ACTIVE CASHIER, MANAGER and CHEF users with `id, uuid, first_name, last_name, name, role, is_manager, on_shift`. No email is returned. | `customers/views/staff_views.py:11`, `customers/services/staff_service.py:5-53`, `alpha_pos_core/base/repositories/user.py:35` |
| Login | `POST /auth-login` with `{"user_id": 7, "password": "1234"}` (the PIN is the password) or `{"email", "password"}`. Missing both identifiers gives 422 `errors.identifier`. | `customers/views/auth_views.py:44`, `customers/requests/auth_requests.py:4` |
| Who may log in | Every role except **ADMIN and WAITER** (403 "Admin accounts cannot log in here") and suspended users (403). In practice that is CASHIER, MANAGER and CHEF. Waiters use `/api/waiters/auth-login`; couriers use `/auth/courier/login/`. | `customers/services/auth_service.py:79-91` |
| Login response | `data: {token, user: {id, uuid, email, first_name, last_name, role, status, branch_id, permissions[]}, active_shift: <Shift> \| null}` | `auth_service.py:21-34,142-149` |
| Login side effects | For CASHIER and MANAGER, login **creates or resumes the user's ACTIVE shift**; `active_shift.resumed` is true or false. If the cashier's active shift is bound to another terminal, login fails with 400 "Cashier active shift is not bound to this terminal…". Login also does an HR auto check-in, and a CASHIER login fires the shift notification (`ShiftNotification.on_cashier_login`). | `auth_service.py:93-140`, `alpha_pos_core/core/shifts/service.py:1097-1299`, `alpha_pos_core/base/services/shift_device.py:21` |
| Token | 64 hex characters (`secrets.token_hex(32)`). Only its hash is stored. Absolute TTL of **7 days**, with no sliding expiry and no refresh endpoint. A 401 means log in again. | `auth_service.py:16,108-117` |
| Sending it | `Authorization: Bearer <token>`. Login also sets an HttpOnly cookie `session_key` (SameSite=Lax, 7 days). If cookie and Bearer are both sent they **must be identical**, otherwise 401 `code: session_credential_conflict`. | `alpha_pos_core/base/helpers/request.py:77-115`, `alpha_pos_core/base/helpers/cookie.py:4` |
| **User-Agent binding** | The session stores the login request's `User-Agent` (first 256 chars). Every later request must send the **same UA**, otherwise 401 "Session client mismatch". Electron main-process / Node `fetch` calls carry a different UA and will fail unless they copy the renderer's. | `alpha_pos_core/base/security/auth.py:43-46,88-92`, `alpha_pos_core/base/security/permissions.py:61` |
| Logout | `POST /auth-logout` ends only the session. **The shift stays ACTIVE** until it is closed explicitly. Logout also does an HR check-out. | `auth_service.py:151-176` |
| Account switch | The login-transition guard skips the root `/auth-login`, so a cashier login can replace another user's session without logging out first. Waiter logins under `/api/waiters/` get 409 `account_switch_requires_logout`. | `alpha_pos_core/base/middlewares/login_transition_guard.py:91-101` |
| Rate limits | Login: 30/min per IP, 5/min per email, 5/min per user_id. Logout 10/min, logout-all 5/min, change-password 3/min, `GET /cashiers` 30/min. Over the limit: **429** `{success:false, message:"Too many requests"}` with `Retry-After`. | `alpha_pos_core/base/security/rate_limit.py:56-62` |
| Password change | `POST /auth-change-password` always returns 403 `code: cloud_managed_credentials`. Staff credentials are edited in the cloud panel and then synced. | `auth_service.py:198-209` |

**Auth error bodies:**
- 401: "Authentication required", "Invalid or expired session", "Session client mismatch", or `session_credential_conflict`.
- 403: "Account is not active", "Session audience not permitted" (a courier token), "Insufficient permissions" (role check), "Staff access required", "Manager access required", or "Admin access required".

### 1.3 Roles and permissions
- **Roles:** ADMIN, MANAGER, CASHIER, WAITER, CHEF, COURIER, USER (`alpha_pos_core/base/models.py:1001-1017`).
- **The server enforces roles only:**
  - `login_required` checks for a session; `role_required(...)` checks roles.
  - `pos_staff_required` = ADMIN/MANAGER/CASHIER.
  - `manager_required` = ADMIN/MANAGER.
  - `admin_required` = ADMIN.
- **Permission keys are not enforced for cashiers.** Keys such as `order.create`, `order.pay`, `order.cancel`, `discount.apply`, `settings.manage`, `reports.view` and `inkassa.manage` (catalog and default role sets in `alpha_pos_core/base/security/permission_catalog.py`) come back in `user.permissions`, where `'*'` means all. On till routes they are checked only for **WAITER** sessions (`waiter_permission`, `alpha_pos_core/base/services/waiter_policy.py:16-48`). No till route uses `permission_required`. The cashier UI has to gate features from `user.permissions` itself.
- **ADMIN-only till routes are unreachable from a till login**, because ADMIN cannot log in on the till. These are the six `/api/fiscalization/*` routes and `POST /api/licensing/plan-change`.
- **CHEF can log in (it is in the picker) but is locked out of the kitchen.** The staff-role list (`customers/views/order_views.py:25`) is ADMIN/CASHIER/MANAGER/WAITER:
  - `GET /orders` pins every non-staff role to the orders that user created (`order_views.py:44-47`), so a CHEF sees an **empty** queue.
  - `GET /orders/<id>` returns 403 (`order_service.py:879-884`).
  - Item and order ready/unready and `PATCH …/status` return 403.
  - `/orders/chef-display` and `/orders/client-display` admit only ADMIN/CASHIER/MANAGER.
  - Only `/products…`, `/categories…` and the anonymous LAN sockets work.
  - A KDS therefore has to run under a CASHIER or MANAGER session, unless the backend adds CHEF to these routes.

### 1.4 Response envelope and errors
- **Success:** `{"success": true, "message": "…", "data": …}` (`alpha_pos_core/base/helpers/response.py`).
  - `data` is omitted when empty (for example add-item, update-item and remove-item return only a message).
  - Most `data` values are objects. Cashbox lists return an array.
  - `GET /shifts/current` returns `"data": null` when there is no shift.
- **Errors from views:** `{"success": false, "message": "…", "errors"?: {field: text}, "code"?: "MACHINE_CODE", "details"?: {…}}`.
- **Status conventions:**

  | Status | Meaning |
  |---|---|
  | 400 | Business rule refused |
  | 401 | Not authenticated |
  | 403 | Role or ownership refused |
  | 404 | Not found |
  | 409 | Conflict or idempotency |
  | 422 | Validation (`errors` map) |
  | 429 | Throttled |
  | 502 | Smart Coin cloud error or `CLOUD_AUTH` |
  | 503 | License kill switch, or Smart Coin `OFFLINE` |

- **Framework errors** (unknown route 404, wrong method 405, Django HTML pages) are rewrapped by `alpha_pos_core/base/middlewares/force_json_middleware.py` as:
  `{"status": "Not Found", "status_code": 404, "success": false, "data": "<original body text>", "meta": {"path", "method", "timestamp"}}`.
  An unhandled exception becomes 500 `{"status": "Internal server error", "status_code": 500, "success": false, "error": {"message"}, "meta"}`.
- **Wire conventions:**
  - Money is always a decimal string such as `"25000.00"`.
  - Timestamps are ISO-8601. The business time zone is `Asia/Tashkent`.
  - Order status on REST is `OPEN | PREPARING | READY | COMPLETED | CANCELLED` (double L). The database stores `CANCELED`, and both spellings are accepted as input (`customers/services/order_service.py:366-382`). **WebSocket events carry the raw database spelling `CANCELED`.**

### 1.5 Idempotency (header `Idempotency-Key`, at most 128 chars, allowed by CORS)
| Route | Behaviour | Source |
|---|---|---|
| `POST /orders/<id>/pay` | Idempotent **even without a header**: the key is derived from actor, path and body. An exact retry while the first call is still in flight (90 s) gets 409 "Duplicate request - original is still in progress." with `Retry-After`; it re-enters after 5 s, using `payment_action_id` to recover. A retry after commit replays the stored response. Reusing a key for a different body gets 409. | `customers/views/order_views.py:360-365`, `alpha_pos_core/base/security/idempotency.py:78-240` |
| `POST /orders/<id>/cancel` | Replayed only when the client sends a key. | `order_views.py:436` |
| `POST /orders/create`, `/orders/<id>/add-item`, `/apply-discount`, `/remove-discount` | Atomic command. The key is **optional for cashiers and required for WAITER** (422 `IDEMPOTENCY_KEY_REQUIRED`). Other errors: 422 `INVALID_IDEMPOTENCY_KEY` / `INVALID_JSON`, 409 `IDEMPOTENCY_KEY_REUSED` / `COMMAND_IN_PROGRESS`. | `alpha_pos_core/base/security/atomic_command.py:26-75` |

### 1.6 License refusal
- `licensing.middleware.LicenseEnforcementMiddleware` runs on every HTTP request **except** OPTIONS, `/healthz` and `/api/licensing/*` (`alpha_pos_core/licensing/middleware.py:26-96`). It sits right after CORS, so the 503 carries CORS headers.
- **Blocked:** HTTP **503**
  `{"success": false, "code": "license_unregistered" | "license_suspended" | "license_expired" | "license_offline_grace_exceeded" | "license_inactive", "status": "UNREGISTERED" | "SUSPENDED" | "EXPIRED" | "ACTIVE" …, "message": "…", "tenant": {"org_name", "email"}, "banner"?: "…"}`
  (`middleware.py:98-120`, `alpha_pos_core/licensing/services/state.py:112-124`).
- WebSockets are closed with code **4403** while blocked.
- `GET /api/licensing/status` always answers 200 (see §2.17).

### 1.7 CORS and CSRF
- The desktop sets `OPEN_LAN=True` (`config/settings.py:15`), which means:
  - `CORS_ALLOW_ALL_ORIGINS=True`.
  - **`CORS_ALLOW_CREDENTIALS=False`**, so cookies are not usable cross-origin; use the Bearer header.
  - CSRF is disabled (`DisableCSRFMiddleware`, and views are `csrf_exempt`).
  - (`alpha_pos_core/alpha_pos_core/settings_base.py:116-119,608-623`)
- Allowed request headers are the corsheaders defaults (`accept`, `authorization`, `content-type`, `user-agent`, `x-csrftoken`, `x-requested-with`) plus **`idempotency-key`**. Any other custom header (for example `X-Device-Id`) fails the browser preflight.

### 1.8 Live updates: WebSockets only, no SSE
There is **no Server-Sent Events endpoint** anywhere on the till: no `text/event-stream` and no streaming response. Realtime uses Channels WebSockets on the same port (`config/asgi.py:28-37`). On the till (OPEN_LAN) the order, KDS, cashier-control and courier-map sockets accept LAN clients **without a token**. The license block still closes them (4403). Treat events as wake-up hints and re-read over REST.

| Socket | Consumer | Messages |
|---|---|---|
| `ws://<ip>:8000/ws/orders/` | `alpha_pos_core/core/realtime/consumers.py:122` | On connect: `{"type": "connected", "group": "orders"}`. After **every Order save** (commit-time), including sync-applied Telegram, QR and other-till orders: `{"channel": "orders", "event": "created" \| "updated", "order": {id, uuid, status, order_origin, is_paid, total_amount, display_id, table_id}}` (`alpha_pos_core/core/realtime/signals.py:185-209`). Courier events are also relayed here as `{"event": "order.status" \| "order.delivered" \| "courier.location", "data": {…}}` (`couriers/realtime.py:55-62`). |
| `ws://<ip>:8000/ws/kds/` | `consumers.py:127` | The same order events. |
| `ws://<ip>:8000/ws/cashiers/` | `consumers.py:132` | Marked a "server → till control channel (lock cashier / force logout)" and elevated (MANAGER/ADMIN when not OPEN_LAN). **Nothing publishes to it in this build.** |
| `ws://<ip>:8000/ws/cashier/?branch=<id>` | `couriers/consumers.py:128` | Courier map. On connect `{"event": "connected", "data": {"branch_id"}}`, then `courier.location {courier_id, order_id, lat, lng, at}`, `order.status {order_id, courier_id, step…}`, `order.delivered`. |
| `ws://<ip>:8000/ws/courier/` | `couriers/consumers.py:77` | The courier mobile app (COURIER token in `?token=` or `Authorization: Token\|Bearer`). |

### 1.9 Health and status
| Route | Answer |
|---|---|
| `GET /healthz` | **text/plain**, not JSON: `ok <APP_GIT_SHA or desktop-<version>>`. Not license-gated (`config/urls.py:21-26`). |
| `GET /api/sync/health` | `{"status": "ok", "mode": "local", "sync_enabled": bool}`. No auth, but license-gated. No envelope. |
| `GET /api/licensing/status` | License snapshot; never blocked. |
| Sync queue / last push | Only through `Authorization: Management <SYNC_MANAGEMENT_TOKEN>` (§2.19). **There is no sync-status route a cashier session can read.** |

---

## 2. Every route the till serves

Counted from `config/urls.py`, `customers/urls.py`, `waiters/urls.py`, `couriers/urls.py`, `couriers/admin_urls.py`, `alpha_pos_core/{cashbox,licensing,fiscalization}/urls.py`, `alpha_pos_core/base/services/sync/views.py:707` and the two WebSocket routers.

**There are 133 HTTP route patterns and 5 WebSocket routes:**

| Group | HTTP routes |
|---|---|
| Cashier (`customers`) | 50 |
| Waiter app | 25 |
| Courier rider app | 23 |
| Sync | 11 |
| Fiscalization | 6 |
| Licensing | 4 |
| Courier dispatch | 4 |
| Cashbox | 3 |
| Misc (Django admin, healthz, waiter web app ×3, QR ×2) | 7 |

The **cashier-relevant surface** is 70 HTTP routes plus 4 sockets: the 50 cashier routes, cashbox 3, courier dispatch 4, licensing 4, fiscalization 6 (ADMIN-only), `/healthz`, `/api/sync/health`, `/api/waiters/settings`, and the order, KDS, cashier-control and courier-map sockets. The current client uses **39 of these 70** (39 of all 133) and **none of the sockets** (§4).

`Client` column: **USED** means the current Smart POS client calls it (file:line in the client repo `src/`). `—` means unused.

Two shapes recur and are referenced by name:
- **OrderListItem** (`customers/services/order_service.py:460-526`): `id, display_id, order_type, order_origin (POS|QR|TELEGRAM), waiter_id, waiter_shift_id, waiter_policy_snapshot, phone_number, delivery_address, description, cashier{id,name}, customer{id,name,phone,is_staff}, status, is_paid, payment_requested_at, total_amount, discount_percent, payments[{method,amount}], place{id,name}, table{id,number}, delivery_person{id,name,phone}, courier_assignment{id(code),pk,code,name,phone,step}, items[{id, product__id, product__name, product__category__id, product__category__name, quantity, detail, price, ready_at}], paid_at, ready_at, created_at, updated_at`.
- **OrderDetail** (`order_service.py:529-605`): the same header fields plus `user{id,name,email}`, `items[{id, product{id,name,category}, quantity, price, subtotal, detail, ready_at, is_ready, preparation_time_seconds, preparation_time_formatted}]`, `items_ready_count, items_total_count, preparation_time_*`.
  - **OrderDetail omits** `uuid`, `subtotal`, `discount_amount`, applied discounts (`order_discount_id`), `order_number` and `chef_queue_number`.

### 2.1 Auth, users, roles (cashier)
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/cashiers` | `customers/views/staff_views.py:11` | public | → `data.cashiers[]` (see §1.2), `data.total` | login picker | USED `IndexPage.vue:230`, `UpdatePage.vue:227` |
| POST | `/auth-login` | `customers/views/auth_views.py:44` | public, throttled | `{user_id\|email, password}` → `data{token,user,active_shift}` | PIN login, opens or resumes the shift | USED `PinPage.vue:227`, `UpdatePage.vue:276` (**PIN sent as a number**, §4) |
| POST | `/auth-logout` | `auth_views.py:70` | session | → message; cookie cleared | end the session (shift stays open) | USED `LogOutButton.vue:71` |
| POST | `/auth-logout-all` | `auth_views.py:88` | session | → message | revoke all of this user's sessions | — |
| GET | `/auth-me` | `auth_views.py:105` | session | → `data` = user fields + `last_login_at` | session check / current user | USED by the main process `src-electron/reporting/reporting-service.ts:629`; tokenless probe `NetworkDiagnostics.vue:402` |
| POST | `/auth-change-password` | `auth_views.py:118` | session | `{current_password,new_password}` → **always 403** `cloud_managed_credentials` | disabled on the till | — |
| GET, DELETE | `/auth-sessions` | `auth_views.py:139` | session | GET → `data.sessions[{id,ip_address,user_agent,last_activity,is_current}]`; DELETE `{session_id}` | list or revoke the user's other sessions | — |

The till has **no user, role or permission management**; it lives in the cloud admin API (`/api/admins/users|roles|permissions`, `alpha_pos_server/admins/urls.py:89-91`), which **is not mounted on the till** (`config/urls.py:1-7`).

### 2.2 Menu
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/categories` | `customers/views/category_views.py:12` | session | `?page, per_page (default 20, max 100), search, status, order_by` → `data.categories[{id,name,slug,description,colors[],status,sort_order,is_deleted,created_at,updated_at}]`, `data.pagination{current_page,total_pages,total_categories,per_page,has_next,has_previous}` | category grid | USED `CreateOrderPage.vue:466` |
| GET | `/categories/active` | `category_views.py:32` | session | → `data.categories[{id,name,slug,description,colors,sort_order}]` (cached, no paging) | all active categories in one call | — |
| GET | `/categories/<id>` | `category_views.py:40` | session | → `data.category` | one category | — |
| GET | `/categories/slug/<slug>` | `category_views.py:48` | session | → `data.category` | by slug | — |
| GET | `/products` | `customers/views/product_views.py:12` | session | `?page, per_page, search, category_ids=1,2, order_by, popular=true\|false` → `data.products[{id,name,description,price,colors,is_instant,category_id,category{id,name,slug},is_deleted,created_at,updated_at}]`, `data.pagination{…,total_products}`. By default the **30-day best sellers come first** (`customers/services/product_service.py:108-121,174-186`). | product grid | USED `CreateOrderPage.vue:583`, `useInstantProducts.ts:36` |
| GET | `/products/category/<id>` | `product_views.py:35` | session | → `data.products[]` (by name), `data.category` | one category, unpaged | — |
| GET | `/products/<id>` | `product_views.py:43` | session | → `data.product` | one product | USED `useKdsOrders.ts:162` (reads `is_instant`) |

**Not on the till:** modifiers or options, sizes, images, availability or stock flags, and product or category editing.
- `is_instant` products (drinks, packaged goods) are born ready and never reach the kitchen.
- Products in an inactive or deleted category are hidden everywhere.
- Product and category CRUD is cloud-only (`/api/admins/products|categories`, not mounted here).

### 2.3 Orders: create, edit, items, status, cancel, refund
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/orders` | `customers/views/order_views.py:31` | session (non-staff see only their own) | `?page, per_page (max 100), statuses=PREPARING,READY, payment_status=PAID\|UNPAID (excludes cancelled), category_ids, user_id, cashier_id, customer_id, order_by` → `data.orders[OrderListItem]`, `data.filters`, `data.pagination{…,total_orders}`. **No date, type or shift filter.** | order list | USED `OrdersPage.vue:468`, `useKdsOrders.ts:91`, `src-electron/reporting/reporting-service.ts:816` |
| POST | `/orders/create` | `order_views.py:171` | session; WAITER needs `Idempotency-Key` | `{items:[{product_id, quantity:int≥1, detail?:str≤1000}] (1–100), order_type: HALL\|DELIVERY\|PICKUP, phone_number?, customer?{name?,phone?}, customer_id?, order_note? (wins over description), description?, delivery_address?:str≤2000, delivery_person_id?, place_id?, table_id?}` → **201** `data{order_id, display_id}`. The order starts PREPARING, or READY when every item is instant. A phone or name upserts the client (`Customer.resolve`). **A cashier or manager needs an ACTIVE shift**, otherwise 400 "An active cashier shift is required to settle money." | new ticket | USED `CreateOrderPage.vue:744` |
| GET | `/orders/<id>` | `order_views.py:61` | session | → `data.order` (OrderDetail) | order detail | USED `OrdersPage.vue:484`, `PaymentConfirmationDialog.vue:768`, `KDSPage.vue:274`, `reporting-service.ts:711,825` |
| POST | `/orders/<id>/add-item` | `order_views.py:234` | session | `{product_id, quantity}` → message only. Merges into an unready, non–Smart Coin line of the same product (instant items always get a new line). Only for **unpaid PREPARING** orders: OPEN, READY and paid orders get 400. | add to an existing ticket | — |
| PATCH | `/orders/<id>/items/<item_id>` | `order_views.py:268` | session | `{quantity}` → message. Smart Coin lines refuse a quantity change (400). Unpaid PREPARING only. | change quantity | — |
| DELETE | `/orders/<id>/items/<item_id>/remove` | `order_views.py:293` | session | → message. Removing the **last** line deletes the order ("Order deleted (no items remaining)"). Unpaid PREPARING only. | remove a line (also a gift line, §3) | — |
| PATCH | `/orders/<id>/status` | `order_views.py:307` | ADMIN/CASHIER/MANAGER/WAITER | `{status}` → `data{status, order: OrderDetail, refund_id}`. Transitions: OPEN→PREPARING/CANCELLED, PREPARING→READY/CANCELLED, READY→COMPLETED/CANCELLED, COMPLETED→CANCELLED; a paid ticket cannot go back to PREPARING (`alpha_pos_core/base/services/order_state.py:5-28`). An illegal transition gives 422. | accept a QR order (OPEN→PREPARING), complete, cancel | USED only for the KDS reopen `useKdsOrders.ts:298`: **broken**, §4 |
| PATCH | `/orders/<id>/type` | `order_views.py:333` | staff roles | `{order_type}` → `data{order_type, order}`. Allowed on paid orders. A table ticket must stay HALL. | switch HALL, DELIVERY or PICKUP | USED `OrdersPage.vue:407`, `OrderInfoDialog.vue:302`, `PaymentConfirmationDialog.vue:513` |
| PATCH, POST | `/orders/<id>/details` | `order_views.py:512` | staff roles | any of `{phone_number, order_note\|description, delivery_address, delivery_person_id}` → `data` = OrderDetail (**not** wrapped in `order`). A phone change re-links the client. After payment a CASHIER cannot change the phone (403). Perk lines block a phone change (400). A legacy courier id gives 409 when the new courier flow owns the order. | edit contact, address, note | — |
| POST | `/orders/<id>/ready` | `order_views.py:395` | staff roles | → `data{status, ready_at, preparation_time_seconds, preparation_time_formatted}` | mark the whole order ready | USED `useKdsOrders.ts:271` |
| POST | `/orders/<id>/cancel` | `order_views.py:437` | session (`order.cancel` for waiters); optional `Idempotency-Key` | `{reason?}` → like status=CANCELLED. Cancelling a **paid** order records a dated **refund** (`OrderRefund`) against the cashier's locked ACTIVE shift. Cancelling twice is idempotent (200). | void unpaid / refund paid | USED `PaymentConfirmationDialog.vue:994` (no `reason`) |

**Not on the till:**
- Splitting an order into two bills (only split *tender* exists, §2.4).
- Partial refunds or line-level voids on a paid order (only a full cancel/refund).
- Merging orders.
- Any list of an order's applied discounts.

**Telegram / Mini App orders** are not created on the till. They arrive by sync pull from the cloud as `order_origin: TELEGRAM`, show up in `/orders`, raise `ws/orders/` "created" events, and feed the receipt print queue (§2.14). QR self-orders arrive as `OPEN` HALL orders with `order_origin: QR` (§2.21).

### 2.4 Payments and payment methods
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| POST | `/orders/<id>/pay` | `order_views.py:366` | ADMIN/CASHIER/MANAGER/WAITER (waiter only by policy); idempotent | `{payments:[{method, amount}], payment_method?: <dominant method>, discount_percent?: 0–100, ≤2dp}` or legacy `{payment_method}`. Methods: `CASH, UZCARD, HUMO, CARD, PAYME` (`MIXED` is output only). → `data{is_paid, order_id, order_uuid, payment_action_id, shift_id, shift_uuid, paid_at, payment_method (one method, MIXED, or null for a zero total), discount_percent, discount_amount, total_amount, payments[{line_index,method,amount}]}`. See the payment rules below. | checkout, split tender | USED `PaymentConfirmationDialog.vue:936` (sends `Idempotency-Key`) |
| GET | `/payment-methods` | `customers/views/payment_views.py:21` | ADMIN/CASHIER/MANAGER/WAITER | → `data.methods[{code,label,icon (inline SVG),color,sort_order,is_active}]` (active only) | payment buttons | USED `usePaymentMethods.ts:89` |

**Payment rules** (`customers/services/order_service.py:52-210,1661-1921`):
- The lines must cover the total. Only CASH may overpay (the change).
- A pay-time `discount_percent` rounds the bill to whole sum.
- A zero total needs `payment_method` with `payments: []`.
- The settling cashier's ACTIVE shift **on this terminal** is locked; without one you get 400.
- Paying moves cash to the drawer, runs the stock transition, queues fiscalization, and credits the order to the collecting cashier.
- 422 `errors.payments`: "Payments do not cover the total" or "Non-cash overpayment is not allowed".
- 400: "Order already paid", or "Cancelled order cannot be paid".

### 2.5 Discounts
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| POST | `/orders/<id>/apply-discount` | `order_views.py:542` | staff roles | `{code}` → `data{order_discount_id, discount_code, discount_amount, order_total, order_discount_total}`; 400/404 with a message (paid, cancelled, already applied, staff-only, not applicable) | apply a discount code | USED `PaymentConfirmationDialog.vue:760` |
| POST | `/orders/<id>/remove-discount` | `order_views.py:557` | staff roles | **`{order_discount_id}`** → `data{order_total, order_discount_total}`; 404 "Order discount not found" when the id is missing or wrong; 400 on a paid order | remove an applied discount | USED `PaymentConfirmationDialog.vue:787`: **broken** (sends `{}`), §4 |
| POST | `/orders/<id>/check-secret-word` | `order_views.py:579` | staff roles; 5/min per IP and 5/5 min per order | `{word}` → applies the matching SECRET_WORD discount (same response as apply) or 400 "Invalid secret word" | secret-word discount | — |

**Not on the till:** listing or creating discounts (cloud `/api/admins/discounts/`). The client only learns `order_discount_id` from the apply response, because OrderDetail does not list applied discounts. Discounts are recomputed against current items on every item change (`order_service.py:680-708`).

### 2.6 Order types
A fixed enum, `HALL | DELIVERY | PICKUP` (`alpha_pos_core/base/models.py:1492-1495`), set on create or with `PATCH /orders/<id>/type`. **There is no order-type catalog endpoint**, so any custom names or sets are client-local.

### 2.7 Tables and waiters (`/api/waiters/`, waiter web app)
Every route below except `settings` is **WAITER-only**, or WAITER/ADMIN for menu, stats and venue-config. A cashier session gets 403. In particular, **a cashier cannot list places or tables**, even though `/orders/create` accepts `place_id` and `table_id`.

| Method | Path | View | Auth | Purpose | Client |
|---|---|---|---|---|---|
| GET, PUT | `/api/waiters/settings` | `waiters/views/settings_views.py:15` | **MANAGER/ADMIN** | `data.settings{waiter_enabled, waiter_payment_mode, waiter_require_shift, waiter_payment_mode_choices[]}`; PUT any of the first three. The waiter policy, editable from the cashier app by a manager. | — |
| POST | `/api/waiters/auth-login` | `waiters/views/auth_views.py:26` | public, WAITER only | waiter login (email + password) | — |
| POST | `/api/waiters/auth-logout` | `auth_views.py:63` | session | | — |
| GET | `/api/waiters/auth-me` | `auth_views.py:80` | session | | — |
| POST | `/api/waiters/auth-change-password` | `auth_views.py:93` | session | | — |
| GET, DELETE | `/api/waiters/auth-sessions` | `auth_views.py:126` | session | | — |
| GET | `/api/waiters/places` | `waiters/views/order_views.py:208` | WAITER | halls / places | — |
| GET | `/api/waiters/tables` | `order_views.py:217` | WAITER | tables with status | — |
| PATCH | `/api/waiters/tables/<id>/status` | `order_views.py:236` | WAITER | set table status | — |
| GET | `/api/waiters/orders` | `order_views.py:23` | WAITER | the waiter's own orders | — |
| POST | `/api/waiters/orders/create` | `order_views.py:42` | WAITER + key | create (table required) | — |
| GET | `/api/waiters/orders/<id>` | `order_views.py:72` | WAITER | | — |
| POST | `/api/waiters/orders/<id>/add-item` | `order_views.py:83` | WAITER + key | | — |
| PATCH | `/api/waiters/orders/<id>/items/<item_id>` | `order_views.py:116` | WAITER | | — |
| DELETE | `/api/waiters/orders/<id>/items/<item_id>/remove` | `order_views.py:140` | WAITER | | — |
| POST | `/api/waiters/orders/<id>/ready` | `order_views.py:152` | WAITER | | — |
| POST | `/api/waiters/orders/<id>/request-payment` | `order_views.py:162` | WAITER | "send to cashier"; the till sees `payment_requested_at` in `/orders` | — |
| POST | `/api/waiters/orders/<id>/cancel` | `order_views.py:175` | WAITER + key | | — |
| POST | `/api/waiters/orders/<id>/apply-discount` | `order_views.py:265` | WAITER | | — |
| POST | `/api/waiters/orders/<id>/remove-discount` | `order_views.py:287` | WAITER | | — |
| POST | `/api/waiters/orders/<id>/check-secret-word` | `order_views.py:322` | WAITER | | — |
| GET | `/api/waiters/menu/products` | `waiters/views/waiter_views.py:25` | WAITER/ADMIN | same as `/products` | — |
| GET | `/api/waiters/menu/categories` | `waiter_views.py:43` | WAITER/ADMIN | same as `/categories/active` | — |
| GET | `/api/waiters/stats` | `waiter_views.py:54` | WAITER/ADMIN | the waiter's stats `?date_from&date_to` | — |
| GET | `/api/waiters/venue-config` | `waiter_views.py:67` | WAITER/ADMIN | venue capabilities | — |

The waiter web app itself is served at `GET /waiter/`, `/waiter/<path>` and `/waiter/sw.js` (`waiters/webapp.py:16,24`).

### 2.8 Shifts and cash
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/shifts/current` | `customers/views/shift_views.py:87` | ADMIN/CASHIER/MANAGER/WAITER | → `data` = Shift or **null** | the caller's open shift with **live stats** | USED `useShift.ts:16,51` |
| POST | `/shifts/start` | `shift_views.py:39` | same | `{shift_template_id?}` → 201 Shift; **400 "User already has an active shift"** (login already opened it) | explicit start (rarely needed) | USED `useShift.ts:20` |
| POST | `/shifts/end` | `shift_views.py:51` | same | `{notes?, counted?: {CASH, UZCARD, HUMO, CARD, PAYME}}` (the blind count, ≥0, 2dp) → Shift (ENDED, frozen totals); 400 "Cannot close shift while N … unpaid", 400 `code: counted_invalid`, 404 "No active shift to end" | cashier's own close with a blind count | USED `useShift.ts:80` (`:30` is dead code) |
| POST | `/shifts/<shift_id>/end` | `shift_views.py:69` | **MANAGER/ADMIN** | same body, but `counted` must contain **all five** methods (400 `counted_required`) | manager closes a chosen cashier's shift | — |
| GET, POST | `/api/cashbox/shifts/<shift_id>/expenses/` | `alpha_pos_core/cashbox/views.py:15` | ADMIN/MANAGER/CASHIER | GET → `data[{id,amount,comment,category,recipient_user,recipient_supplier,created_at}]`. POST `{amount (>0, ≤2dp), category_id?, comment?, recipient_user_id? \| recipient_supplier_id?}` → 201 `data{id,amount,shift_id}`. Refused when it exceeds drawer or register cash (422) or the shift is not active (400). A supplier recipient also lowers the supplier balance. | money paid **out of** the drawer | USED `ExpensesPage.vue:292` / `ExpensesPage.vue:534` |
| GET, POST | `/api/cashbox/categories/` | `cashbox/views.py:40` | GET staff; **POST MANAGER/ADMIN** | GET → `data[{id,name,sort_order,reporting_group}]`. POST `{name, sort_order?, reporting_group?: REVIEW\|PAYROLL\|RENT\|…}` → 201 | expense categories | USED `ExpensesPage.vue:324` / `ExpensesPage.vue:374` |
| GET | `/api/cashbox/recipients/search/?q=` | `cashbox/views.py:64` | ADMIN/MANAGER/CASHIER | → `data{users[{id,name,role}], suppliers[{id,name,balance}]}` (15 each); 403 when the user has no branch | expense recipient picker | USED `ExpensesPage.vue:441` |

**Shift object** (`alpha_pos_core/core/shifts/service.py:3009-3239`): `id, uuid, user{id,uuid,name}, shift_template, start_time, end_time, status, device_id, treasury_settlement_eligible, total_orders, total_revenue, cash_collected, is_live_stats, duration_minutes, reconciliation`, plus the batched list metrics: `gross_revenue, net_revenue, card_collected, payme_collected, expenses_total, cancelled_count, cancelled_amount, expected_cash, expected_cash_source, variance, reported, reported_by, avg_ticket, items_sold, avg_prep_time, peak_hour`. Login's `active_shift` also carries `resumed`.

**Not on the till:**
- Inkassa (cash collection) and cash-in.
- Safe or treasury moves.
- Shift reconciliation, which runs in the cloud panel after close.
- Shift history lists.

The only cash movements a till can make are sales (pay), refunds (cancelling a paid order) and drawer expenses.

### 2.9 Customers (client base)
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/clients?q=` | `customers/views/client_views.py:23` | ADMIN/CASHIER/MANAGER | with `q` → `data.clients[{id,name,phone,telegram_id,is_staff,created_at}]` (20, name or phone search); without `q` it behaves like lookup | type-ahead | — |
| GET | `/clients/lookup?phone=` | `client_views.py:23` | same | → `data{client, stats{order_count,total_spent,gross_spent,refund_amount,last_order_at}, orders[OrderListItem ×20], frequent_products[{product_id,name,times_ordered,total_qty} ×8]}`; 404 "Client not found" | returning customer and history | USED `OrderDetailsDialog.vue:288`, `stores/operator.ts:438` |
| GET | `/clients/<id>` | `client_views.py:36` | same | same as lookup | by id | — |

There is no client create or edit route. Clients are created implicitly by a phone or name on `/orders/create` or `/orders/<id>/details`.

### 2.10 Couriers and delivery (till dispatch)
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/api/couriers/` | `couriers/admin_views.py:52` | ADMIN/MANAGER/CASHIER | → `data[{id (code "CR-001"), pk, name, phone, vehicle, plate, online, rating, branch}]` | courier picker (new Courier domain) | USED `useCouriers.ts:58` |
| POST | `/api/couriers/assign` | `admin_views.py:74` | same | `{order_id, courier_id (pk) \| courier (code) \| courier_id:null (unassign), fee?, addr_text?, addr_landmark?, addr_lat?, addr_lng?, distance_km?}` → `data{order_id, courier, step, courier_assignment}`; 409 conflict; pushes `order.assigned` to the courier app | dispatch | USED `useCouriers.ts:100` (`order_id, courier_id, addr_text` only) |
| POST | `/api/couriers/create` | `admin_views.py:242` | **MANAGER/ADMIN** | `{first_name, last_name, phone, password?(≥8), branch_id?}` → `data{id, code, phone, courier{…}, expires_at, qr{v:2,type:"courier_login",server,token,expires_at}}`; 409 duplicate phone | provision a courier with a login QR | USED `CourierQrSettings.vue:183` |
| POST | `/api/couriers/<pk>/regenerate` | `admin_views.py:258` | **MANAGER/ADMIN** | `{password?}` → same payload (a new one-time QR); a password resets and revokes the mobile sessions | rotate the courier QR | USED `CourierQrSettings.vue:204` |
| GET | `/couriers` | `customers/views/order_views.py:485` | ADMIN/CASHIER/MANAGER | → `data.items[{id,name,phone}]` (legacy `DeliveryPerson`) | legacy picker | USED `useCouriers.ts:71` |
| POST | `/orders/<id>/courier` | `order_views.py:495` | staff roles | `{delivery_person_id \| null}` → `data{id, delivery_person_id}`; 409 when the new flow owns the order | legacy assign | USED `useCouriers.ts:106` |

Assignment steps are `ASSIGNED → READY → PICKED_UP → ON_WAY → DELIVERED`, plus `DECLINED` (`couriers/models.py:167-176`). They are reflected in `courier_assignment.step` on orders and on `ws/cashier/`.

### 2.11 Courier rider app (mobile audience; COURIER token, not for the cashier client)
`couriers/views.py`:

| Group | Routes |
|---|---|
| Auth | `POST /auth/courier/login/` :85 (`{qr}` or `{phone,password}`), `refresh/` :140, `revoke/` :163, `logout/` :190 |
| Profile and feeds | `GET /courier/me/` :201, `orders/active/` :207, `orders/completed/` :219, `stats/today/` :229, `balance/` :285, `notifications/` :335; `POST notifications/read/` :346; `GET shift/reconciliation/` :369 |
| Shift, location, push | `POST /courier/location/` :439, `shift/online/` :456, `shift/share-location/` :467, `shift/settle/` :486, `push-token/` :505 |
| Payments | `POST /payments/create/` :525, `/payments/<id>/refund/` :556, `/payments/webhook/` :570 (public webhook) |
| Order actions | `POST /orders/<id>/accept/` :388, `/decline/` :402, `/status/` :417 |

**23 routes; the client uses none.**

### 2.12 Kitchen / KDS
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/orders/chef-display` | `order_views.py:476` | **ADMIN/CASHIER/MANAGER** (not CHEF) | → `data.orders[{id, display_id, chef_queue_number, priority, user, total_amount, is_paid, items[{id,product_name,quantity,detail,is_ready,ready_at,preparation_time_*}], items_ready, items_total, progress_percent, created_at}]`. Only PREPARING orders from the last 24 h, instant items left out, at most 200, oldest first, **`⚡` priority app orders first** (`order_service.py:2125-2183`). | KDS queue | — |
| POST | `/orders/<id>/items/<item_id>/ready` | `order_views.py:409` | ADMIN/CASHIER/MANAGER/WAITER | → `data{item{…}, order{id,display_id,status,all_items_ready,ready_at,preparation_time_*}, items_status[…]}`; the last item auto-readies the order | tick one item | USED `useKdsOrders.ts:262` |
| POST | `/orders/<id>/items/<item_id>/unready` | `order_views.py:423` | same | → `data{item_id, order_status}`; reopens READY → PREPARING; unpaid only | untick | USED `useKdsOrders.ts:262,294` |
| POST | `/orders/<id>/ready` | `order_views.py:395` | same | see §2.3 | bump the whole order | USED `useKdsOrders.ts:271` |
| WS | `/ws/kds/` | see §1.8 | LAN | order events | live refresh | — |

### 2.13 Client (customer-facing) display
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/orders/client-display` | `order_views.py:467` | ADMIN/CASHIER/MANAGER | → `data{processing[{id,display_id,user,total_amount,status,is_paid,items_ready,items_total,progress_percent,created_at}], finished[{id,display_id,user,total_amount,is_paid,completed_at,preparation_time_*}]}`. Kitchen orders only; finished = READY in the last 5 min; 200 each. | "preparing / ready" board | USED `ClientDisplayPage.vue:418` |
| WS | `/ws/orders/` | §1.8 | LAN | order events | live refresh | — (the client opens a nonexistent SSE stream instead, §4) |

### 2.14 Printing (online-order receipts)
A durable outbox for **TELEGRAM-origin** orders that synced from the cloud (`customers/services/print_service.py`, models in `customers/models.py:12,27`).

| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| POST | `/orders/print-jobs/claim` | `order_views.py:88` | ADMIN/MANAGER/CASHIER | → `data{job: {id, claim_token, attempt, lease_expires_at, order: OrderDetail} \| null, delivery_contract: "durable-claim-ack-v1"}`. The same session gets the same claim until ack, fail or lease expiry (180 s by default). | lease the next receipt | USED `useTelegramReceiptPrintJobs.ts:89` |
| POST | `/orders/print-jobs/<claim_token>/ack` | `order_views.py:110` | same | → `data{job_id, state, printed_at, already_printed}`; 404 or 409 | printed | USED `useTelegramReceiptPrintJobs.ts:84,128` |
| POST | `/orders/print-jobs/<claim_token>/fail` | `order_views.py:140` | same | `{error\|message}` → `data{job_id, state, retryable:true}` | printer failed | USED `useTelegramReceiptPrintJobs.ts:63` |

The till has **no receipt-layout or printer settings API**. Templates, printers and print policy are client-local. `ws/orders/` events carry `order_origin` as a wake-up hint for `claim`.

### 2.15 Reports
**There are no report endpoints on the till.** What a till client can show:
- **Live shift stats** from `GET /shifts/current` (revenue, cash, card, Payme, expenses, cancellations, expected cash, average ticket, items sold, prep time, peak hour).
- **Waiter stats**, through WAITER/ADMIN sessions only.
- A customer's history (`/clients/lookup`).

Dashboards and P&L are cloud-only (`/api/admins/…`).

### 2.16 Settings
| Setting | Where |
|---|---|
| Waiter policy | `GET/PUT /api/waiters/settings` (MANAGER) |
| Expense categories | `POST /api/cashbox/categories/` (MANAGER) |
| Courier provisioning | `/api/couriers/create` and `/regenerate` (MANAGER) |
| Everything else (menu, users, roles, discounts, stock, printers, receipts, order types) | cloud panel or client-local; **no till API** |

### 2.17 License
| Method | Path | View | Auth | Request → response | Purpose | Client |
|---|---|---|---|---|---|---|
| GET | `/api/licensing/status` | `alpha_pos_core/licensing/views.py:21` | public, never blocked | → `data{status, expires_at, last_heartbeat_at, grace_until, message, is_blocked, reason, balance, days_remaining, warn}` | banner, blocked screen, top-up warning | USED `useLicenseStatus.ts:76` |
| POST | `/api/licensing/setup` | `views.py:75` | public; 5/5 min per IP, 3/5 min per email | `{email, plan_id?}` → control-centre result; 409 `already_registered` | first-run registration | — (the AlphaPOS desktop panel registers: `desktop/bridge.py:1288`) |
| GET | `/api/licensing/plans` | `views.py:130` | public | control-centre plans (raw shape) | plan picker in setup | — (desktop panel: `bridge.py:1297`) |
| POST | `/api/licensing/plan-change` | `views.py:145` | **ADMIN** (unreachable from a till login) | `{plan_id, note?}` | request a plan change | — |

### 2.18 Fiscalization (all **ADMIN**, so unreachable from a till login)
`alpha_pos_core/fiscalization/views.py`:

| Method | Path | Line |
|---|---|---|
| GET | `/api/fiscalization/status` | :17 |
| POST | `/api/fiscalization/mode` `{mode}` | :24 |
| POST | `/api/fiscalization/orders/<id>/fiscalize` | :39 |
| POST | `/api/fiscalization/retry` | :47 |
| GET | `/api/fiscalization/receipts?status=` | :54 |
| POST | `/api/fiscalization/test` | :66 |

Fiscalization runs by itself after `pay` (`order_service.py:711-718`). The client uses none of these routes.

### 2.19 Sync (machine-to-machine; not for a cashier session)
`alpha_pos_core/base/services/sync/views.py`:

| Route | Line | Auth |
|---|---|---|
| `GET /api/sync/health` | :31 | public; see §1.9 |
| `POST /api/sync/receive` | :123 | branch token |
| `GET, POST /api/sync/shift-close/ack` | :303 | branch token |
| `GET /api/sync/changes` | :471 | branch token |
| `GET /api/sync/status` | :363 | Management token |
| `POST /api/sync/trigger` | :378 | Management token |
| `POST /api/sync/trigger-pull` | :690 | Management token |
| `POST /api/sync/full-push` | :397 | Management token |
| `GET /api/sync/queue` | :416 | Management token |
| `DELETE /api/sync/queue/clear` | :437 | Management token |
| `GET /api/sync/report` | :461 | Management token |

The Management token is `Authorization: Management <SYNC_MANAGEMENT_TOKEN>`; without it you get 401. A cashier client cannot show sync state.

### 2.20 Smart Coin (details in §3)
| Method | Path | View | Auth | Purpose | Client |
|---|---|---|---|---|---|
| GET | `/coins/member?code=SC…` or `?phone=…` | `customers/views/coin_views.py:40` | ADMIN/CASHIER/MANAGER | decode a member QR (offline), the local client, and the live member card | — |
| POST | `/orders/<id>/gift` | `coin_views.py:91` | same | claim a `GIFT-XXXXXX` code in the cloud and add its 0-price line | — |
| POST | `/orders/<id>/gift/release` | `coin_views.py:129` | same | give a gift back (after its line is removed) | — |
| POST | `/orders/<id>/perk` | `coin_views.py:161` | same | add one unit of a level perk at member price | — |

### 2.21 Public QR self-order and misc
| Method | Path | View | Auth | Purpose | Client |
|---|---|---|---|---|---|
| GET | `/api/qr/menu/<token>/` | `alpha_pos_core/notifications/views/qr_order_views.py:46` | public signed table token; 60/min | table, categories and products for the diner's phone | — |
| POST | `/api/qr/order/<token>/` | `qr_order_views.py:82` | public; 10/min | `{items, note?}` → creates an **OPEN** HALL order (`order_origin: QR`) that the cashier must accept (status → PREPARING) | — |
| GET | `/healthz` | `config/urls.py:21` | public | §1.9 | USED `useNetworkStatus.ts:87` |
| * | `/admin/` | Django admin | Django staff | not for the client | — |

There is no till route to mint table QR tokens; that is the cloud's `/api/admins/qr/…`.

---

## 3. Smart Coin at the till

Sources:
- Contract: `docs/SMART_COIN_TILL_API.md`.
- Till code: `customers/views/coin_views.py`, `customers/services/coin_bridge.py`, `customers/services/coin_code.py`, and `customers/services/order_service.py:671-678,1174-1278,2011-2032`.
- Cloud code: `alpha_pos_server/smartfood/views/till_coin_views.py`, `smartfood/services/coin_member.py:430-474`, `coin_rewards.py:270-366`, `coin_perks.py:99-182`.
- Cloud docs: `docs/smart-coin/PERKS.md`, `GROWTH.md`.

### 3.1 Division of labour
- **The till's jobs:**
  1. Identify the member and put the **canonical phone on the order before payment**.
  2. Add gift lines, which are claimed in the cloud.
  3. Add level-perk lines, which are checked against the cloud member card.
- **The cloud credits the coins** after the *paid* order syncs, using the lines at the prices paid. The sync interval is 30 s ("usually within a minute"). Nothing on the till computes coins, and there is no "earn" call.
- **Prerequisite:** cloud sync must be configured (cloud URL plus the branch sync token). The till calls the cloud's `/api/sync/coins/{config, member, gifts/claim, gifts/release}` with that token (`coin_bridge.py:32-64`). The till never raises on these calls:

  | Call | Timeout |
  |---|---|
  | GET | 1.5 s |
  | POST | 3 s |

  Any exception counts as "offline" (status 0).
- **Gap:** the program switch, coin name and key version live only in the cached config file. **No till route exposes them.** The client can only tell the program state from the member card (perks are null while the program is off).

### 3.2 Reading the member QR / code
- **Format:** the Telegram Mini App shows a QR whose content is `SC` + 11 digits, 13 characters in all: `SC <version 1–9> <9 enciphered national digits> <Damm check digit>`, e.g. `SC14622033711`.
  - It is fixed per phone, so stickers and screenshots work.
  - The display form is `SC 1462 2033 711`.
  - Normalising uppercases and strips spaces, dashes, tabs and newlines (`coin_code.py:80-87`).
- **The scanner is a keyboard wedge:** it types the characters and then Enter, within about 50 ms. Route the one input field "Telefon yoki Smart Coin kodi" by its shape:

  | Normalised input | Treat as | Call |
  |---|---|---|
  | starts with `SC`, 13 chars, digits after `SC` | member code | `GET /coins/member?code=<raw>` |
  | starts with `GIFT-` | gift code | `POST /orders/<id>/gift` |
  | anything else | phone | `GET /coins/member?phone=<raw>` |

  Never pass an `SC…` code through the phone normaliser.
- **Offline decode, on the till side:**
  - The code is an 8-round Feistel cipher over 10⁴×10⁵ using HMAC-SHA256 with one key per version.
  - The Damm digit catches any single typo or adjacent swap before decoding.
  - The keys come from the cloud's `GET /api/sync/coins/config`: `{enabled, policy_version, coin_name{uz,ru,en}, code_version, code_keys:[{version, key(base64)}]}`.
  - They are cached in `DATA_DIR/smart_coin.json` (mode 600) and refreshed when older than 6 h. When a code has an unknown version, or there are no keys yet, the till tries one immediate refresh before failing (`coin_bridge.py:96-141`).
  - The client never needs the keys.

### 3.3 `GET /coins/member?code=SC…` | `?phone=90 123 45 67`
Roles: ADMIN, CASHIER, MANAGER. `code` wins when both are sent.

```jsonc
{"success": true, "data": {
  "phone": "998901234567",              // canonical; put THIS on the order
  "code_used": true,
  "client": {"id": 12, "name": "Ali", "phone": "998901234567", "telegram_id": null,
             "is_staff": false, "created_at": "…"} ,          // local till client, or null
  "online": true,                        // did the cloud answer
  "coins": {                             // null when offline
    "found": true, "phone": "998901234567", "name": "Ali V.", "claimed": true,
    "balance": 1240,
    "level":           {"index": 2, "code": "KUMUSH", "name": "Kumush"},   // earned
    "effective_level": {"index": 3, "code": "OLTIN",  "name": "Oltin"},    // show this chip
    "gifted_level": {"level": {…}, "until": "2026-11-27", "from_name": "Aziz"} | null,
    "visit_days_90": 17, "next_level_visits_needed": 7, "active_gifts": 1,
    "today_special": "HAPPY_HOUR" | null,          // bonus-rule code (a Nitro DOUBLE shows as one)
    "today_special_name": "baxtli soat",           // Uzbek label; "" when none — show this
    "today_multiplier": "2",
    "perks": {                                      // each null unless unlocked (claimed member, level, program live)
      "member_price": {"product_id": 12 | null, "product_uuid": "…", "cloud_product_id": 40,
                       "name": "Smart burger", "member_price": 25000, "per_order": 1} | null,
      "free_sauce":   {"product_ids": [5, 6], "product_uuids": […], "cloud_product_ids": […],
                       "per_order": 1, "min_subtotal": 0} | null,
      "drink_upsize": {"product_ids": [], "category_ids": [3], "product_uuids": […], "category_uuids": […],
                       "cloud_product_ids": […], "cloud_category_ids": […], "per_order": 2} | null
    },
    "subscriptions": [{"plan_name": "Kofe oylik", "ends_on": "2026-11-26", "today_left": 1}],
    "nitro_active": ["DOUBLE"]
  }
}}
```

Notes on the card:
- **Ids:** `product_id(s)` and `category_ids` are **this till's ids**. They are mapped from the cloud's sync UUIDs, and rows the till does not have yet are dropped (`coin_bridge.py:155-199`). Never use the `cloud_*` ids.
- **Money:** perk amounts are integer sums.
- **Unknown phone:** `found: false, claimed: false, balance: 0`, the lowest level, and all perks null.

**Errors** (422, `code`):

| Code | Meaning |
|---|---|
| `INVALID_CODE` | malformed or bad check digit |
| `INVALID_PHONE` | not a valid UZ mobile number |
| `NO_KEYS` | no keys cached and the refresh failed |
| `UNKNOWN_VERSION` | new key version and offline |

The Uzbek messages are in the doc and are also returned as `message`. A cloud outage is **not an error**: you get 200 with `coins: null, online: false`.

**What to show** (owner policy is editable: never hard-code level codes, rule codes or the number of levels):

| State | Show |
|---|---|
| Online, `found` | name, `effective_level` chip, balance, "N ta sovgʻa" when `active_gifts > 0`, a `today_special_name ×today_multiplier` badge, and "Smart Coffee Club · bugun N ta" from `subscriptions[].today_left` |
| Online, not found | "Yangi mijoz — tangalar shu buyurtmadan boshlanadi" |
| Offline | the phone and local client name, plus "Tanga keyin qoʻshiladi (internet yoʻq)". The sale goes ahead. |

`nitro_active` is information only.

### 3.4 Attach the member to the order
| Case | How | Notes |
|---|---|---|
| New order | `POST /orders/create` with `customer: {phone: data.phone, name?}` or `phone_number` | Upserts the client by phone. |
| Existing unpaid order | `PATCH /orders/<id>/details {"phone_number": data.phone}` | Re-links the client as well (`order_service.py:2011-2032`). |
| Unpaid order with **perk** lines | — | A phone change gives 400 "Remove the Smart Coin perk lines before changing the phone". Gift lines do not block it. |
| Paid order | — | CASHIER gets 403 "Only a manager can change the phone of a paid order". MANAGER and ADMIN may change it. |

The phone is the only membership key stored on the order. No member id is stored.

### 3.5 Earning
- Earning is automatic in the cloud, keyed on the phone of the **paid** order. A new phone starts earning from its first order and keeps the coins when the person joins the app later. There is no till call.
- The receipt cannot show the exact coins, because they are computed after sync. The suggested line is: "Smart Coin: tangalar Telegram ilovada (@smartfood_bot)".

### 3.6 Gifts, including Coffee Club daily codes
- **Code format:** `GIFT-` + 6 characters from `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`, case-insensitive (cloud `smartfood/services/loyalty_service.py:33-37`).
- **Sources:** `CATALOG` (bought with coins), `WEEKLY`, `BIRTHDAY`, `GAME`, `REFERRAL`, `BLOGGER`, or `SUB` (today's Smart Coffee Club drink). Optional uz labels: Tangaga, Hafta sovgʻasi, Tugʻilgan kun, Omad gʻildiragi, Doʻst taklifi, Bloger, Coffee Club.
- **Coffee Club codes are ordinary gift codes** with `source: SUB`:
  - Valid only on their business day (until 03:00 Tashkent).
  - A plan for app orders only answers `GIFT_NOT_FOR_TILL`.
  - Selling a Coffee Club plan happens in the cloud panel; **there is no till route for it**.

**`POST /orders/<id>/gift {"code": "GIFT-7KQ2PZ"}`** (ADMIN, CASHIER, MANAGER; `coin_views.py:91-122`):
1. The till checks the code shape (422 `INVALID_GIFT_CODE`), that the order exists (404 `NOT_FOUND`) and that it is unpaid (409 `ORDER_PAID`).
2. The till calls the cloud `gifts/claim {code, order_uuid, cashier_uuid}`, which **reserves** the gift for this order.
3. The till adds one line of the gift product (matched by sync UUID) at price 0, with `detail = "Smart Coin GIFT-7KQ2PZ"`.
   - This works on unpaid **PREPARING or READY** orders; a kitchen item re-opens READY to PREPARING.
   - It is idempotent per code: a second scan returns `already_added: true`.
   - If the line cannot be added, the till releases the reservation itself (best effort).
4. Then re-read the order. The kitchen gets the line like any other.

```jsonc
{"success": true, "message": "Gift added to order", "data": {
  "item_id": 881, "already_added": false,
  "gift": {"redemption": {"code": "GIFT-7KQ2PZ", "reward_name": "Non burger standart",
                          "kind": "FREE_PRODUCT", "source": "CATALOG"},
           "product_uuid": "…", "product_name": "Non burger BONUS", "quantity": 1}}}
```

A retried scan while offline, when the line is already on the order, returns 200 `already_added: true, gift: null`.

| Status / `code` | Meaning |
|---|---|
| 503 `OFFLINE` | the cloud was not reached |
| 404 `GIFT_NOT_FOUND` | no such code |
| 409 `GIFT_USED` (`details.order_uuid, fulfilled_at`) | already used |
| 409 `GIFT_IN_USE` (`details.order_uuid`) | reserved for another order |
| 409 `GIFT_EXPIRED` / `GIFT_CANCELED` | |
| 409 `GIFT_NOT_FOR_TILL` | no till product (hand it over manually), or a Coffee Club plan without POS/QR |
| 409 `GIFT_ON_APP_ORDER` (`details.order_uuid`) | already on a Mini App order; do not add it |
| 404, **no `code`** | gift product not on this till yet: "sync and try again" |
| 400 | "Gifts can be added to preparing or ready orders only" (e.g. an OPEN QR order), or "A gift product must cost 0" |
| 409 `ORDER_PAID` | |
| 422 `INVALID_GIFT_CODE`, or the cloud's 422 `VALIDATION_ERROR` | |
| 502 `CLOUD_AUTH` | the cloud refused the till's sync token. It is never a 401, so the cashier is not logged out. |
| 502 `CLOUD_<status>` | a cloud 5xx |

**Reservation lifecycle** (cloud `resolve_reservations`):
- RESERVED becomes FULFILLED when the order syncs as **paid**.
- It goes back to ISSUED when the order is cancelled, or still unpaid after `gifts.reservation_hours` (12 by default, owner-editable).
- A gift on an app order follows that app order.

**Removing a gift from an unpaid order:**
1. `DELETE /orders/<id>/items/<item_id>/remove`. As with any removal, this works **only while PREPARING**, so a gift on a READY order cannot be removed without re-opening it.
2. `POST /orders/<id>/gift/release {"code": "GIFT-…"}` → 200 `{"success": true, "data": {"released": true}}`. Errors:
   - 409 `GIFT_LINE_PRESENT`: remove the line first.
   - 409 `ORDER_PAID`, or the cloud's `GIFT_ORDER_PAID`.
   - 409 `GIFT_NOT_ON_ORDER`.
   - 404 `GIFT_NOT_FOUND`.
   - 503 `OFFLINE`.
   - 502 `CLOUD_AUTH`.

Cancelling the order needs no release call; the cloud frees the gift when the cancelled order syncs.

### 3.7 Level perks: "price of the day" (member price), free sauce, drink upsize
**`POST /orders/<id>/perk {"perk": "member_price" | "free_sauce" | "drink_upsize", "product_id": <till product id>}`** adds **one unit** as its own line (call it again for a second unit). Roles: ADMIN, CASHIER, MANAGER (`coin_views.py:161-215`, `order_service.py:1221-1278`).
- The phone must already be on the order (409 `NO_PHONE`).
- The backend fetches the member card **for the order's phone**, so internet is required (503 `OFFLINE`).

| perk | allowed product | line price | `detail` |
|---|---|---|---|
| `member_price` (product of the day) | `perks.member_price.product_id` | `member_price` | `Smart Coin Aʼzolar narxi` |
| `free_sauce` | one of `perks.free_sauce.product_ids`; needs the non–Smart Coin subtotal ≥ `min_subtotal` | 0 | `Smart Coin Bepul sous` |
| `drink_upsize` | in `product_ids`, or its category in `category_ids` | the product's own price (the till has no sizes; the note tells the barista to hand over the next size) | `Smart Coin Bepul kattalashtirish` |

**200 response:**
```jsonc
{"success": true, "message": "Perk added to order",
 "data": {"item_id": 902, "price": "25000", "list_price": "32000.00", "saving": "7000.00", "detail": "Smart Coin Aʼzolar narxi"}}
```

**Errors:**

| Status / `code` | Meaning |
|---|---|
| 422 `INVALID_PERK` | |
| 422 `VALIDATION_ERROR` | no `product_id` |
| 404 `NOT_FOUND` | order or product |
| 409 `ORDER_PAID` | |
| 409 `NO_PHONE` | |
| 503 `OFFLINE` | |
| 409 `PERK_LOCKED` | this member does not have the perk |
| 409 `PERK_PRODUCT` | not an allowed product, or the member-price product is not on this till |
| 409 `PERK_LIMIT` | more than `per_order` |
| 409 `PERK_MIN_SUBTOTAL` | |
| 400 | the order is not PREPARING or READY; the price is out of range; the order-total limit |

**Smart Coin lines in general** (gift and perk):
- Every line whose `detail` starts with `"Smart Coin "` is **one unit**. A quantity change is refused (400).
- A normal add of the same product creates a separate full-price line.
- A perk line is removed with the ordinary DELETE; no cloud call is needed.
- OrderDetail has no flag for these lines; detect them by the `detail` prefix.

### 3.8 Mini App (app) orders seen by the till
- They arrive by sync with `order_origin: TELEGRAM`, **already priced** with their perks and gifts. The perk label is appended to each item's `detail`.
- **Priority orders:** the `description` starts with `⚡` followed by the owner-editable kitchen label, e.g. `⚡ NAVBATSIZ · Oltin`.
  - `GET /orders/chef-display` puts them first with `"priority": true`.
  - `/orders` and `/orders/<id>` have **no** `priority` field, so check the `⚡` prefix yourself.
- **Free delivery:** a description containing `Delivery 0 (gift)` means a free-delivery gift was used. **Do not add the delivery product.**
- A gift already used in an app order answers `GIFT_ON_APP_ORDER` if it is scanned at the till.

### 3.9 Internet vs offline
| Action | Offline? |
|---|---|
| Decode an `SC…` code into a phone | **Yes**, once the keys are cached. The very first decode, or a new key version, needs internet once. |
| Phone → canonical phone + local client | **Yes** |
| Balance, level, perks, subscriptions | No: `coins: null, online: false` |
| Attach the phone, create the order, pay | **Yes**. Coins are credited after the next successful sync. |
| Gift claim | No (503 `OFFLINE`), except a retried scan already on the order |
| Gift release, perk | No |

**Latency budget for the UI:**

| Call | Worst case |
|---|---|
| `/coins/member` | ≤1.5 s, plus ≤1.5 s more for a key refresh |
| `/gift` | ≤3 s, plus 3 s for a best-effort release when adding the line fails |
| `/perk` | ≤1.5 s |

### 3.10 Smart Coin flow in short
1. On the order screen, a single autofocused input routes by shape: `SC…`, `GIFT-…` or phone.
2. `GET /coins/member?code=|phone=` → canonical `data.phone`, the local client and the live card (or offline).
3. Show the name, `effective_level`, balance, gifts count, today's special and Coffee Club; use the offline fallback text when offline.
4. Put `data.phone` on the order: `customer.phone` on create, or `PATCH /orders/<id>/details {phone_number}`.
5. Optionally apply perks one unit at a time with `POST /orders/<id>/perk`, using `perks.*` till ids. This needs internet and the phone already on the order.
6. Scan gift and Coffee Club codes with `POST /orders/<id>/gift`, then re-read the order. To undo: DELETE the line, then `POST …/gift/release`.
7. Pay as usual. The cloud credits coins and fulfils the reserved gifts after sync. Print the static Smart Coin receipt line.

## 4. Used vs unused, and broken calls

Sources:
- Client inventory of `~/Projects/otabek-smart-pos/src` and `src-electron`. Client paths are relative to `src/` unless they start with `src-electron/`.
- Every "broken" item below was re-checked against both the client line and the backend code.

### 4.1 Coverage
| Group | Routes | Used | Unused |
|---|---|---|---|
| Cashier root (`customers/urls.py`) | 50 | 30 | 20 |
| Cashbox | 3 | 3 | 0 |
| Courier dispatch `/api/couriers/` | 4 | 4 | 0 |
| Licensing | 4 | 1 | 3 (setup and plans are done by the desktop panel; plan-change is ADMIN-only) |
| Fiscalization | 6 | 0 | 6 (ADMIN-only) |
| `/healthz` | 1 | 1 | 0 |
| `/api/sync/health` | 1 | 0 | 1 |
| `/api/waiters/settings` | 1 | 0 | 1 |
| **Cashier-relevant total** | **70** | **39** | **31** |
| Other audiences: waiter app (24), courier rider app (23), sync machine routes (10), QR (2), Django admin and waiter web app (4) | 63 | 0 | 63 |
| WebSockets | 5 | 0 | 5 |

**Unused cashier routes (20):**
- Auth and sessions: `/auth-logout-all`, `/auth-change-password` (always 403 anyway), `/auth-sessions`.
- Menu: `/categories/active`, `/categories/<id>`, `/categories/slug/<slug>`, `/products/category/<id>`.
- Customers: `/clients?q=`, `/clients/<id>`.
- Smart Coin: `/coins/member`, `/orders/<id>/gift`, `/orders/<id>/gift/release`, `/orders/<id>/perk`.
- Order editing: `/orders/<id>/add-item`, `PATCH /orders/<id>/items/<item_id>`, `DELETE /orders/<id>/items/<item_id>/remove`, `/orders/<id>/details`.
- Other: `/orders/<id>/check-secret-word`, `/orders/chef-display`, `/shifts/<id>/end`.

**Calls to routes that do not exist:** 11 paths in 18 call sites.
- The SSE `/orders/stream`.
- 10 `/api/admins/*` paths in 17 call sites.

### 4.2 Broken calls
| # | Client file:line | Call | What happens on the till | Fix |
|---|---|---|---|---|
| 1 | `composables/useOrderStream.ts:56` (opened at `:99`; consumers `pages/OrdersPage.vue:566`, `pages/KDSPage.vue:399`, `pages/ClientDisplayPage.vue:482`) | SSE `GET /orders/stream?token=<bearer>`, listening for `order.created\|updated\|status_changed\|paid\|cancelled` | **No such route, and no SSE anywhere on the till.** The request gets a JSON-wrapped 404, and EventSource retries forever (backoff 2→30 s) on every page that mounts it. The bearer token travels in the URL. In practice, live updates come only from 3 s polling. | Use `ws://<ip>:8000/ws/orders/` (and `/ws/kds/`). Each message is `{channel:'orders', event:'created'\|'updated', order:{id, status, order_origin, is_paid, …}}`; re-fetch on each one (§1.8). |
| 2 | 17 call sites: `pages/settings/CategoriesSettings.vue:264,326,331,359,393`, `ProductsSettings.vue:333,346,423,426,453`, `UsersSettings.vue:486,577,584,618`, `RolesSettings.vue:195,196,231` | `/api/admins/categories[/<id>\|/reorder]`, `/api/admins/products[/<id>]`, `/api/admins/users[/<id>]`, `/api/admins/permissions`, `/api/admins/roles[/<name>]` | **Not mounted on the till** (`config/urls.py:1-7`), so every call 404s. These routes exist only on the cloud server (`alpha_pos_server/admins/urls.py:89-120`), under cloud-admin auth that a till Bearer cannot pass. The client's own `composables/useShift.ts:64-65` comment already says there is no `/api/admins/*` on the local edition. | Drop these screens from the cashier app, or link to the cloud panel. Menu and staff are cloud-managed and synced down. |
| 3 | `components/PaymentConfirmationDialog.vue:787` | `POST /orders/<id>/remove-discount` with body `{}` | The backend needs `order_discount_id` (`customers/views/order_views.py:562`, `alpha_pos_core/discounts/services/discount_service.py:561-583`), so the call returns 404 "Order discount not found". That 404 is swallowed by `validateStatus`. **The UI then resets to the undiscounted total while the server keeps the discount.** A card payment of the full amount fails with 422 "Non-cash overpayment is not allowed". A cash payment books only the discounted total to the drawer, and the customer's extra cash is not shown as change. | Keep `data.order_discount_id` from the apply response (`discount_service.py:548-556`) and send it. Re-read `total_amount` afterwards. |
| 4 | `composables/useKdsOrders.ts:298` | `PATCH /orders/<id>/status {"status":"PREPARING"}`, the KDS "reopen" of a READY order that has no ready items | READY→PREPARING is not a legal transition (`alpha_pos_core/base/services/order_state.py:5-28`); only the item `unready` route can reopen. The call returns **422** "Illegal order status transition". | Reopen through `POST /orders/<id>/items/<item_id>/unready`, or add a backend reopen route. |
| 5 | CHEF on the KDS: `router/index.ts:46-49` and `pages/PinPage.vue:253` send CHEF to `/kds`, which then calls `useKdsOrders.ts:91,262,271,294,298` and `KDSPage.vue:274` | `GET /orders`, item ready/unready, order ready, status, `GET /orders/<id>` | `GET /orders` is pinned to the chef's own orders, so the list is **empty**. Every mutation gets 403 "Insufficient permissions", and the detail gets 403 (§1.3). **A KDS run by a chef shows nothing and can bump nothing.** | Run the KDS under a cashier or manager session, or add CHEF to the staff roles (`order_views.py:25`, `:44-47`) and to the chef-display roles. That is a backend change. |
| 6 | `pages/PinPage.vue:227-230`, `pages/UpdatePage.vue:276-279` | `POST /auth-login {"password": +pin}`, which sends the PIN as a JSON number | Leading zeros are lost. PIN `0123` is checked as `123` and gets 401 "Invalid credentials". PIN `0000` becomes `0`, which fails the required-field check: 422 "Missing required fields: password" (`alpha_pos_core/base/requests/base.py:13`). | Send the PIN as a string. |
| 7 | `pages/UpdatePage.vue:276` (the manager gate on the update screen) | `POST /auth-login` used only to verify a manager PIN | This is a real login. It **opens or resumes the manager's shift** and records an HR check-in (`customers/services/auth_service.py:93-140`). The token is thrown away, which leaves a live 7-day session. A wrong PIN's 401 reaches the global interceptor (`boot/axios.ts:122-129`), which **logs the current cashier out**. | Needs a backend "verify PIN" route. Failing that, log the gate session out immediately and handle the 401 locally. |

### 4.3 Shape mismatches (the route exists, the fields do not)
| Client | Expects | Till sends |
|---|---|---|
| `pages/KDSPage.vue:244-255`, Telegram badge | `source / order_source / channel / origin / is_telegram`, and `customer.telegram_id` on `/orders` rows | `order_origin` (`POS\|QR\|TELEGRAM`) on every list and detail row. List `customer` has no `telegram_id`. As a result the client makes **one extra `GET /orders/<id>` per ticket** (`KDSPage.vue:274`) to match `user.email` against `tg-…@telegram.local`. |
| `composables/useKdsOrders.ts:91+`, item fields | `is_instant, is_ready, preparation_time_seconds, status` on list items | List items carry only `id, product__*, quantity, detail, price, ready_at`. `is_ready` and `preparation_time_*` exist only in OrderDetail, and `is_instant` only on `/products`. |
| `pages/IndexPage.vue:230`, the picker | `email` | Never sent (by design, for privacy) |
| `composables/useLicenseStatus.ts:76` | Optional `tenant`, and reason `control_center_url_missing` | `/status` never returns `tenant`, and `reason` is only ever one of the `license_*` codes |
| `composables/useShift.ts:51` | `expected_by_method` | Not sent; expected amounts per tender are computed at close |
| `pages/ExpensesPage.vue:374` | `sort_order` in the create response | `{id, name, reporting_group}` |
| `src-electron/reporting/reporting-service.ts:711,825` | `order_number, payment_cashier, unit_price/line_total` | OrderDetail has none of these. `order_number` exists in the database, but no till route exposes it. |
| `pages/OrdersPage.vue:468` | `items_count` | Not sent; the client falls back to `items.length` |

### 4.4 Client-side handling issues (the call is correct, the handling is not)
- **Orphan sessions:** `pages/IndexPage.vue:377-379` clears the token locally without calling `POST /auth-logout`. Server sessions accumulate, each with a 7-day TTL.
- **Skipped error handling:** calls made with `validateStatus: () => true` bypass the 401 logout and the 503 `license_*` flip.
- **Unbounded READY tab:** the KDS "READY" tab fetches **every READY order ever**, every 3 s. On the till, READY becomes COMPLETED only through courier delivery (`couriers/services.py:531`) or `PATCH status COMPLETED`, and the client never sends the latter.
- **QR self-orders never reach the kitchen:** they arrive as `OPEN`, and nothing in the client moves them to PREPARING. The KDS reads PREPARING/READY only, so these orders can only be paid or cancelled.
- **Float rounding on the pay total (low risk):** the client computes the total in floating point (`components/PaymentConfirmationDialog.vue:688-689`, `Math.round(base*(1-pct/100))`), while the server uses exact decimals rounded half-up (`order_service.py:1760-1764`). They can differ by 1 so'm when the bill is an odd multiple of 50 and the percentage is, for example, 7%: for 250 the client gets 232 and the server 233. An exact card payment then fails with 422 "Payments do not cover the total". I found no mismatch for bills in multiples of 500.
- **Lost instant-product cache:** `composables/useInstantProducts.ts:36` treats any non-200 as an empty page and overwrites the cached instant-product set with `[]`.

## 5. Capabilities the client never exposes, by priority

| # | Capability | Why it matters | Endpoints |
|---|---|---|---|
| 1 | **Smart Coin at the counter** | The whole loyalty program has no UI today: member QR or phone with level, balance and today's special; gift and Coffee Club codes; level perks (member price of the day, free sauce, drink upsize); gift release; priority app orders. | `GET /coins/member`, `POST /orders/<id>/gift`, `POST /orders/<id>/gift/release`, `POST /orders/<id>/perk`, `PATCH /orders/<id>/details {phone_number}`, `DELETE /orders/<id>/items/<item_id>/remove`, `GET /orders/chef-display` (`priority`). See §3. |
| 2 | **Editing an open ticket** | Today the client can only create, change type, pay and cancel. It cannot add to an order, change quantities, remove lines, or fix the phone, address or note afterwards. Smart Coin needs these too: attaching a phone later, removing gift and perk lines. | `POST /orders/<id>/add-item`, `PATCH /orders/<id>/items/<item_id>`, `DELETE /orders/<id>/items/<item_id>/remove`, `PATCH\|POST /orders/<id>/details` |
| 3 | **Live updates over WebSocket** | Replaces the dead SSE and four 3-second pollers: orders, KDS, client display, and the print-queue wake-up. | `ws://<ip>:8000/ws/orders/`, `/ws/kds/`, `/ws/cashier/` |
| 4 | **The full order lifecycle** | Accept QR self-orders (OPEN→PREPARING). Complete served orders (READY→COMPLETED), which keeps READY lists short. Cancel with a reason and show the refund. Highlight a waiter's "send to cashier" request. Show origin badges. | `PATCH /orders/<id>/status`, `POST /orders/<id>/cancel {reason}` (→ `refund_id`), and the fields `payment_requested_at`, `order_origin` |
| 5 | **A server-side kitchen queue** | Priority orders first, instant items dropped, `chef_queue_number`, 24 h cut-off, and one call instead of paging `/orders` plus a detail call per ticket. CHEF access is a backend change (§4.2 #5). | `GET /orders/chef-display`, the item ready/unready routes, `ws/kds/` |
| 6 | **Customer search and profile** | Type-ahead search, lifetime spend, favourite products for a one-tap re-order, and order history. | `GET /clients?q=`, `GET /clients/<id>`, `GET /clients/lookup` (`stats`, `frequent_products`), `GET /orders?customer_id=` |
| 7 | **Discounts done right** | Secret-word discounts, and a correct remove (§4.2 #3). | `POST /orders/<id>/check-secret-word {word}`, `POST /orders/<id>/remove-discount {order_discount_id}` |
| 8 | **Manager tools on the till** | Close another cashier's shift with a full blind count. Waiter service policy. Manage or revoke sessions. | `POST /shifts/<id>/end` (all five tenders), `GET/PUT /api/waiters/settings`, `GET/DELETE /auth-sessions`, `POST /auth-logout-all` |
| 9 | **Courier dispatch detail** | Delivery fee, address, landmark, coordinates and distance on assignment; a live courier map; step tracking. | `POST /api/couriers/assign` (`fee, addr_text, addr_landmark, addr_lat, addr_lng, distance_km`), `ws/cashier/`, `courier_assignment.step` |
| 10 | **Small conveniences** | One cached category call, unpaged category products, and a "sync is off, so coins and Telegram orders are delayed" indicator. | `GET /categories/active`, `GET /products/category/<id>`, `GET /api/sync/health` |
| 11 | **License first run** (low priority) | Already handled by the AlphaPOS desktop panel (`desktop/bridge.py:1288-1339`). | `GET /api/licensing/plans`, `POST /api/licensing/setup` |

**Not on the till at all.** These need backend work before any UI can exist:
- Administration of the menu, users, roles and discounts. This lives only in the cloud `/api/admins/*` and is synced down.
- Stock. There are no till routes; when enabled, stock is deducted automatically on order status changes.
- Reports beyond the live shift stats, plus inkassa, safe/treasury, shift history and reconciliation.
- Listing places and tables for a cashier (those routes are waiter-only), and minting table QR tokens.
- Modifiers and sizes, splitting a bill, partial refunds, and merging orders.
- Receipt and printer settings. These are client-local by design.
- A Smart Coin config endpoint (program on/off, coin name), a level catalogue, the daily deal outside a member card, and Coffee Club plan sales.
- `priority` outside chef-display, and `order_number` anywhere.
- A "verify manager PIN" route that does not open a shift.
