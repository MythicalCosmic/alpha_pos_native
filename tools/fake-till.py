"""A stand-in Alpha POS till for a PC with no till: design review, screenshots,
and `alpha-pos --drive` (README.md, "Testing without a screen").

    python tools/fake-till.py [port]          (default 18100, loopback only)
    python tools/fake-till.py [port] shehir   (Şehir Cafe's menu, for its edition)
    python tools/fake-till.py [port] sultan   (Sultan Tandir: a bakery in Istanbul,
                                               lira with kuruş, UTC+3, +90 phones)
    ALPHA_POS_SERVER=http://127.0.0.1:18100 alpha-pos ...

It answers the routes the app calls with the till's {success, data}
envelope, keeps orders in memory (a restart brings the demo data back) and
holds the live sockets (/ws/orders/, /ws/kds/) open, so the app shows
"Online". Every demo person signs in with PIN 1234. Nothing leaves this PC.
The first dishes are cheap on purpose: the drive pays 100 000 cash.
"""

import base64
import hashlib
import json
import random
import socket
import struct
import sys
import threading
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

LOCK = threading.Lock()
# Şehir Cafe's menu and orders (their edition: no Smart Coin, Telegram orders
# carrying the cloud's number in their note).
SHEHIR = len(sys.argv) > 2 and sys.argv[2] == "shehir"
# Sultan Tandir's bakery in Istanbul: lira with kuruş, Istanbul time, Turkish
# phones; the payment methods stay the till server's four seeded ones (the
# Sultan edition shows only cash and card whatever the till lists).
SULTAN = len(sys.argv) > 2 and sys.argv[2] == "sultan"
TZ = timezone(timedelta(hours=3 if SULTAN else 5))


def cents(amount):
    """'42.50' -> 4250 (kuruş or tiyin)."""
    return round(float(amount) * 100)


def money(c):
    """4250 -> '42.50'."""
    return f"{c // 100}.{c % 100:02d}"


def now_iso(minutes_ago=0):
    return (datetime.now(TZ) - timedelta(minutes=minutes_ago)).isoformat(timespec="seconds")


STAFF = [
    {"id": 44, "first_name": "Dilnoza", "last_name": "Karimova", "role": "CASHIER", "on_shift": True},
    {"id": 43, "first_name": "Aziz", "last_name": "Rahimov", "role": "MANAGER", "is_manager": True, "on_shift": False},
    {"id": 45, "first_name": "Sardor", "last_name": "Tursunov", "role": "CASHIER", "on_shift": False},
    {"id": 46, "first_name": "Malika", "last_name": "Yusupova", "role": "CASHIER", "on_shift": False},
    {"id": 47, "first_name": "Javohir", "last_name": "Aliyev", "role": "CHEF", "on_shift": False},
    {"id": 48, "first_name": "Nilufar", "last_name": "Saidova", "role": "CASHIER", "on_shift": False},
    # Call-centre staff: online orders and deliveries only (as the till 1.0.48 answers).
    {"id": 49, "first_name": "Gulnora", "last_name": "Operator", "role": "OPERATOR", "on_shift": False},
]

CATEGORIES = [
    (1, "Hot doglar", "#D2493A"),
    (2, "Ichimliklar", "#2F7FD0"),
    (3, "Lavashlar", "#C9932B"),
    (4, "Pitsalar", "#CF5E2E"),
    (5, "Tovuq", "#B8742E"),
    (6, "Non burgerlar", "#8A5A3C"),
    (7, "Salatlar", "#3E9B5B"),
    (8, "Burgerlar", "#E0782B"),
    (9, "Choylar", "#7A5AC8"),
    (10, "Kofe", "#6B4A35"),
    (11, "Desertlar", "#C0508A"),
    (12, "Souslar", "#9A7A20"),
    (13, "Boshqalar", "#3C4655"),
]

DISHES = {
    1: [("Hot Dog mini", 8000), ("Hot Dog Kanada", 10000), ("Hot Dog achchiq", 12000), ("Longer", 14000),
        ("Hot dog combo 45 ming", 45000), ("Hot dog asarti", 30000), ("Hot dog combo 42 ming", 42000),
        ("Hot Dog go'shtli", 28000), ("Hot Dog smart", 22000),
        ("Hot Dog karalevskiy", 28000), ("Hot Dog dabl", 19000), ("Hot Dog qazili", 30000),
        ("Hot Dog Halapeno", 18000), ("Hot Dog sirli", 18000)],
    8: [("Klassik burger", 32000), ("Chizburger", 36000), ("Dabl chizburger", 48000), ("Smart burger", 52000),
        ("Tovuq burger", 34000), ("Baliq burger", 39000), ("Achchiq burger", 37000), ("BBQ burger", 44000),
        ("Qo'ziqorinli burger", 41000), ("Bolalar burger", 24000), ("Burger kombo", 59000), ("Mega burger", 64000)],
    3: [("Lavash klassik", 28000), ("Lavash pishloqli", 32000), ("Lavash tovuqli", 30000), ("Lavash achchiq", 29000),
        ("Shaurma", 27000), ("Tandir lavash", 34000)],
    4: [("Pitsa Margarita", 65000), ("Pitsa Pepperoni", 78000), ("Pitsa Smart Food maxsus", 89000), ("Pitsa tovuqli", 72000),
        ("Pitsa to'rt pishloq", 85000), ("Pitsa go'shtli", 82000)],
    5: [("Tovuq qanotlari 6 dona", 36000), ("Tovuq strips", 32000), ("Nagets 9 dona", 29000), ("Tovuq oyoqchalari", 34000)],
    6: [("Non burger", 22000), ("Non burger pishloqli", 25000), ("Non burger dabl", 31000)],
    7: [("Sezar salat", 32000), ("Grek salat", 29000), ("Olivye", 22000)],
    2: [("Coca-Cola 0,5 l", 9000), ("Coca-Cola 1 l", 14000), ("Fanta 0,5 l", 9000), ("Sprite 0,5 l", 9000),
        ("Micco 0,5 l", 8000), ("Micco 1 l", 12000), ("Suv 0,5 l", 4000), ("Sok apelsin", 12000), ("Moxito", 18000)],
    9: [("Ko'k choy", 5000), ("Qora choy", 5000), ("Limonli choy", 8000), ("Mevali choy", 15000)],
    10: [("Amerikano", 15000), ("Kapuchino", 20000), ("Latte", 22000), ("Espresso", 12000)],
    11: [("Chizkeyk", 25000), ("Muzqaymoq", 12000), ("Tiramisu", 28000)],
    12: [("Ketchup", 3000), ("Mayonez", 3000), ("Pishloqli sous", 4000), ("Achchiq sous", 3000)],
    13: [("Kartoshka fri", 16000), ("Kartoshka fri katta", 22000), ("Paket", 1000)],
}

if SHEHIR:
    CATEGORIES = [
        (1, "Hot Dog", "#D2493A"),
        (2, "Ichimliklar", "#2F7FD0"),
        (3, "Lavash", "#C9932B"),
        (4, "Pizza", "#CF5E2E"),
        (5, "Chicken", "#B8742E"),
        (6, "Non Burger", "#8A5A3C"),
        (7, "Sandwich", "#3E9B5B"),
        (8, "Burger va Durum", "#E0782B"),
        (11, "Muzqaymoq", "#C0508A"),
        (12, "Souslar", "#9A7A20"),
        (13, "Boshqalar", "#3C4655"),
    ]
    DISHES = {
        1: [("Hot Dog Kichik", 12000), ("Hot Dog Canada", 15000), ("Hot Dog Achchiq", 17000), ("Longer Standart", 18000),
            ("Hot Dog Sirli", 18000), ("Hot Dog Shehir", 22000), ("Hot Dog Go'shtli", 28000), ("Hot Dog Karalevskiy", 28000),
            ("Hot Dog Assorti", 30000), ("Hot Dog Qazili", 30000)],
        8: [("Burger", 30000), ("Burger Chiz", 33000), ("Chiken Chiz", 30000), ("Dabl Burger", 40000), ("Dabl Chiz", 44000),
            ("Donar Burger", 33000), ("Durum", 32000), ("Shehir Burger", 45000)],
        3: [("Lavash Standart (Kichik)", 32000), ("Lavash Standart (Katta)", 36000), ("Lavash Tandir", 38000), ("Lavash Sirli", 38000),
            ("Lavash Achchiq", 36000), ("Lavash Halapino", 37000), ("Lavash Big", 45000), ("Donar", 48000), ("Toster", 28000)],
        4: [("Pizza Margarita (Kichik)", 54000), ("Pizza Peperoni (O'rta)", 73000), ("Pizza Assorti (Katta)", 109000), ("Pizza Qazili (O'rta)", 106000)],
        5: [("Strips (5 ta)", 25000), ("Shehir Strips (5 ta)", 21000), ("Naggets (6 ta)", 26000), ("Qanotcha (5 ta)", 25000), ("Salat Sezar", 28000)],
        6: [("Non Burger Kichik", 32000), ("Non Burger Standart", 36000), ("Non Burger Sirli", 38000), ("Non Burger Tovuq", 32000)],
        7: [("Club Sandwich", 36000), ("Club + Fri Sandwich", 43000)],
        2: [("Milliy Cola 0.5 L", 8000), ("Milliy Cola 1.5L", 12000), ("Flavis 0.5L", 8000), ("Suv Oddiy 0.5L", 3000),
            ("Moxito klassik", 15000), ("Moxito mango", 15000), ("Choy oddiy", 4000), ("Kofe kapuchino", 10000)],
        11: [("Muzqaymoq 10 000", 10000), ("Muzqaymoq 0.5 kg", 30000)],
        12: [("Ketchup sous", 2000), ("Sirniy sous", 2000), ("Halapino sous", 3000)],
        13: [("Fri", 15000), ("Fri katta", 28000), ("Non", 4000)],
    }

if SULTAN:
    # Placeholder names and prices (the owner's catalogue comes later); the
    # standard non at 25 TL and the premium at 35 TL are from their brief.
    CATEGORIES = [
        (1, "Non", "#B07F25"),
        (2, "Somsa", "#C9932B"),
        (3, "Pryanik", "#8A5A3C"),
        (4, "Patir", "#9A6A2E"),
        (5, "Korjik", "#C0508A"),
        (6, "Qurt", "#7A6656"),
        (7, "Malako", "#2F7FD0"),
        (8, "Ichimliklar", "#3E9B5B"),
    ]
    DISHES = {
        1: [("Non 1", 25), ("Non 2", 35)],
        2: [("Somsa 1", 30), ("Somsa 2", 30), ("Somsa 3", 35)],
        3: [("Pryanik 1", 20), ("Pryanik 2", 20), ("Pryanik 3", 22.5)],
        4: [("Patir non", 60)],
        5: [("Korjik", 15)],
        6: [("Qurt", 40)],
        7: [("Malako", 42.5)],
        8: [("Choy", 7.5), ("Ayran", 12.5), ("Suv 0,5 l", 10)],
    }

PRODUCTS = []
_pid = 100
for cat, items in DISHES.items():
    color = next(c[2] for c in CATEGORIES if c[0] == cat)
    for name, price in items:
        _pid += 1
        PRODUCTS.append({"id": _pid, "name": name, "price": money(cents(price)), "colors": [color], "category_id": cat,
                         "is_instant": cat in ((7, 8) if SULTAN else (8, 12))})
PRODUCT_BY_ID = {p["id"]: p for p in PRODUCTS}

METHODS = [
    {"code": "CASH", "label": "Naqd", "color": "#0E8655", "sort_order": 1, "is_active": True},
    {"code": "UZCARD", "label": "Uzcard", "color": "#2F6BDB", "sort_order": 2, "is_active": True},
    {"code": "HUMO", "label": "Humo", "color": "#1F9AA0", "sort_order": 3, "is_active": True},
    {"code": "PAYME", "label": "Payme", "color": "#00A8C6", "sort_order": 4, "is_active": True},
    {"code": "CLICK", "label": "Click", "color": "#1F6FE0", "sort_order": 5, "is_active": True},
]

ORDERS = {}
_next_order = [1200]
_next_item = [9000]


def product_by_name(name):
    return next(p for p in PRODUCTS if p["name"] == name)


def make_order(lines, status, paid, minutes_ago, kind="HALL", origin="POS", phone=None, address=None, note=None, cashier=44):
    _next_order[0] += 1
    oid = _next_order[0]
    items = []
    total = 0
    for name, qty, ready in lines:
        p = product_by_name(name)
        _next_item[0] += 1
        price = cents(p["price"])
        total += price * qty
        items.append({"id": _next_item[0], "product": {"id": p["id"], "name": p["name"]}, "product_id": p["id"], "product_name": p["name"],
                      "category_id": p["category_id"], "quantity": qty, "price": p["price"], "subtotal": money(price * qty),
                      "detail": None, "is_ready": ready})
    order = {"id": oid, "display_id": oid - 1100, "order_type": kind, "order_origin": origin, "status": status, "is_paid": paid,
             "phone_number": phone, "delivery_address": address, "description": note, "total_amount": money(total),
             "payments": [{"method": "CASH", "amount": money(total)}] if paid else [],
             "cashier": {"id": cashier, "name": "Dilnoza Karimova"}, "items": items,
             "created_at": now_iso(minutes_ago), "paid_at": now_iso(minutes_ago) if paid else None}
    ORDERS[oid] = order
    return order


def seed_shehir():
    make_order([("Lavash Tandir", 2, False), ("Fri", 1, False), ("Milliy Cola 0.5 L", 2, False)], "OPEN", False, 2, kind="DELIVERY",
               origin="TELEGRAM", phone="+998901234567", address="Marhamat, Navbahor ko'chasi 7, 2-qavat",
               note="Telegram buyurtma #412 · To'lov: naqd · Eshik qo'ng'irog'i ishlamaydi · Aziza (@aziza)")
    make_order([("Pizza Peperoni (O'rta)", 1, False)], "PREPARING", False, 9, kind="PICKUP", origin="TELEGRAM",
               phone="+998931231208", note="Telegram buyurtma #409 · To'lov: karta")
    make_order([("Hot Dog Shehir", 2, True), ("Hot Dog Karalevskiy", 1, False), ("Milliy Cola 1.5L", 1, False)], "PREPARING", True, 7)
    make_order([("Lavash Sirli", 3, False), ("Choy oddiy", 2, False)], "PREPARING", False, 11, kind="PICKUP", phone="+998935554433")
    make_order([("Shehir Burger", 1, True), ("Shehir Strips (5 ta)", 1, True), ("Kofe kapuchino", 2, False)], "PREPARING", True, 14)
    make_order([("Dabl Chiz", 2, False), ("Pizza Assorti (Katta)", 1, False), ("Moxito mango", 3, False)],
               "PREPARING", True, 19, kind="DELIVERY", phone="+998977001122", address="Yunusobod 4-mavze, 7-uy")
    make_order([("Burger", 1, True), ("Milliy Cola 0.5 L", 1, True)], "READY", True, 23)
    make_order([("Naggets (6 ta)", 1, True), ("Flavis 0.5L", 1, True)], "READY", True, 26, kind="PICKUP")
    make_order([("Qanotcha (5 ta)", 2, True), ("Fri katta", 1, True)], "READY", False, 31)
    for i in range(14):
        make_order([(random.choice(PRODUCTS)["name"], random.randint(1, 3), True)], "COMPLETED", True, 40 + i * 9)
    make_order([("Pizza Margarita (Kichik)", 1, False)], "CANCELLED", False, 95)
    # The cloud's number is not synced: every Telegram order reaches the till as 1.
    for o in ORDERS.values():
        if o["order_origin"] == "TELEGRAM":
            o["display_id"] = 1


def seed_sultan():
    make_order([("Somsa 1", 4, False), ("Choy", 2, False)], "OPEN", False, 2, kind="DELIVERY", phone="+905321234567",
               address="Fatih, Akşemsettin Mah. 12, 3. kat", note="Kapıda ödeme")
    make_order([("Non 1", 10, False), ("Non 2", 4, False)], "PREPARING", False, 6, kind="PICKUP", phone="+905551231208")
    make_order([("Somsa 2", 3, True), ("Ayran", 2, False)], "PREPARING", True, 9)
    make_order([("Patir non", 2, False), ("Malako", 1, False)], "PREPARING", False, 12, kind="PICKUP", phone="+902125551234")
    make_order([("Somsa 3", 6, True), ("Pryanik 3", 2, True)], "READY", True, 18)
    make_order([("Korjik", 4, True), ("Qurt", 1, True)], "READY", True, 24, kind="PICKUP")
    for i in range(14):
        make_order([(random.choice(PRODUCTS)["name"], random.randint(1, 3), True)], "COMPLETED", True, 40 + i * 9)
    make_order([("Pryanik 1", 3, False)], "CANCELLED", False, 95)


def seed():
    if SHEHIR:
        return seed_shehir()
    if SULTAN:
        return seed_sultan()
    make_order([("Chizburger", 2, False), ("Kartoshka fri", 1, False), ("Coca-Cola 0,5 l", 2, False)], "OPEN", False, 2, origin="QR")
    make_order([("Pitsa Pepperoni", 1, False), ("Sezar salat", 1, False)], "OPEN", False, 4, kind="DELIVERY", origin="TELEGRAM",
               phone="+998901234567", address="Chilonzor 9-kvartal, 12-uy, 45-xonadon", note="⚡ Tezroq iltimos")
    make_order([("Hot dog combo 45 ming", 2, True), ("Hot Dog karalevskiy", 1, False), ("Micco 1 l", 1, False)], "PREPARING", True, 7)
    make_order([("Lavash pishloqli", 3, False), ("Ko'k choy", 2, False)], "PREPARING", False, 11, kind="PICKUP", phone="+998935554433")
    make_order([("Smart burger", 1, True), ("Tovuq strips", 1, True), ("Latte", 2, False)], "PREPARING", True, 14)
    make_order([("Mega burger", 2, False), ("Pitsa Smart Food maxsus", 1, False), ("Moxito", 3, False), ("Chizkeyk", 2, False)],
               "PREPARING", True, 19, kind="DELIVERY", phone="+998977001122", address="Yunusobod 4-mavze, 7-uy")
    make_order([("Klassik burger", 1, True), ("Coca-Cola 0,5 l", 1, True)], "READY", True, 23)
    make_order([("Nagets 9 dona", 1, True), ("Fanta 0,5 l", 1, True)], "READY", True, 26, kind="PICKUP")
    make_order([("Tovuq qanotlari 6 dona", 2, True), ("Kartoshka fri katta", 1, True)], "READY", False, 31)
    for i in range(14):
        make_order([(random.choice(PRODUCTS)["name"], random.randint(1, 3), True)], "COMPLETED", True, 40 + i * 9)
    make_order([("Pitsa Margarita", 1, False)], "CANCELLED", False, 95)


seed()

SHIFT = {"id": 229, "uuid": "shift-229", "status": "OPEN", "user": {"id": 44, "name": "Dilnoza Karimova"},
         "start_time": now_iso(6 * 60 + 25), "device_id": "fake", "duration_minutes": 385, "total_orders": 38,
         "total_revenue": "2846000.00", "cash_collected": "1532000.00", "card_collected": "1012000.00", "payme_collected": "302000.00",
         "expenses_total": "85000.00", "expected_cash": "1447000.00", "cancelled_count": 1, "cancelled_amount": "65000.00",
         "avg_ticket": "74900.00", "items_sold": 112, "peak_hour": "13:00", "avg_prep_time": 9.5}

EXPENSES = [{"id": 1, "amount": "60000.00", "comment": "Non", "category": "Mahsulot", "recipient_supplier": "Non sexi", "created_at": now_iso(200)},
            {"id": 2, "amount": "25000.00", "comment": "Taksi", "category": "Transport", "recipient_user": "Sardor Tursunov", "created_at": now_iso(90)}]
if SULTAN:
    # The same shift in lira, with kuruş, and no Payme.
    SHIFT.update({"total_revenue": "2846.50", "cash_collected": "1832.50", "card_collected": "1014.00", "payme_collected": "0.00",
                  "expenses_total": "85.00", "expected_cash": "1747.50", "cancelled_amount": "65.00", "avg_ticket": "74.91"})
    EXPENSES = [{"id": 1, "amount": "60.00", "comment": "Un", "category": "Mahsulot", "recipient_supplier": "Un deposu", "created_at": now_iso(200)},
                {"id": 2, "amount": "25.00", "comment": "Taksi", "category": "Transport", "recipient_user": "Sardor Tursunov", "created_at": now_iso(90)}]
EXPENSE_CATEGORIES = [{"id": 1, "name": "Mahsulot", "sort_order": 1}, {"id": 2, "name": "Transport", "sort_order": 2},
                      {"id": 3, "name": "Xo'jalik", "sort_order": 3}, {"id": 4, "name": "Avans", "sort_order": 4}]
COURIERS = [{"pk": 1, "name": "Bekzod", "phone": "+998901112233", "vehicle": "Damas", "online": True},
            {"pk": 2, "name": "Ulug'bek", "phone": "+998902223344", "vehicle": "Moped", "online": True},
            {"pk": 3, "name": "Shoxrux", "phone": "+998903334455", "vehicle": "Velosiped", "online": False}]


def user_for(uid):
    s = next((x for x in STAFF if x["id"] == uid), STAFF[0])
    return {"id": s["id"], "uuid": f"u{s['id']}", "email": "", "first_name": s["first_name"], "last_name": s["last_name"],
            "role": s["role"], "status": "ACTIVE", "permissions": ["*"] if s["role"] == "MANAGER" else []}


def recompute(order):
    total = sum(cents(i["price"]) * i["quantity"] for i in order["items"])
    for i in order["items"]:
        i["subtotal"] = money(cents(i["price"]) * i["quantity"])
    order["total_amount"] = money(total)


def chef_orders():
    out = []
    for o in sorted(ORDERS.values(), key=lambda x: x["created_at"]):
        if o["status"] != "PREPARING":
            continue
        items = [{"id": i["id"], "product_name": i["product_name"], "quantity": i["quantity"], "detail": i["detail"], "is_ready": i["is_ready"]}
                 for i in o["items"] if not PRODUCT_BY_ID[i["product_id"]]["is_instant"]]
        if not items:
            continue
        out.append({"id": o["id"], "display_id": o["display_id"], "chef_queue_number": o["display_id"], "is_paid": o["is_paid"], "items": items,
                    "items_ready": sum(1 for i in items if i["is_ready"]), "items_total": len(items), "created_at": o["created_at"],
                    "description": o["description"], "priority": bool(o["description"] and o["description"].startswith("⚡"))})
    return out


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stdout.write("%s %s\n" % (datetime.now().strftime("%H:%M:%S"), fmt % args))
        sys.stdout.flush()

    def reply(self, data=None, status=200, success=True, message="", raw=None, ctype="application/json"):
        body = raw.encode() if raw is not None else json.dumps({"success": success, "message": message, "data": data}).encode()
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n <= 0:
            return {}
        try:
            return json.loads(self.rfile.read(n) or b"{}")
        except ValueError:
            return {}

    # --- websocket (live order events) ---
    def websocket(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        sock = self.connection

        def frame(text, opcode=0x1):
            data = text.encode()
            head = bytes([0x80 | opcode])
            if len(data) < 126:
                head += bytes([len(data)])
            else:
                head += bytes([126]) + struct.pack(">H", len(data))
            sock.sendall(head + data)

        group = "kds" if "kds" in self.path else "orders"
        try:
            frame(json.dumps({"type": "connected", "group": group}))
            sock.settimeout(20)
            while True:
                try:
                    hdr = sock.recv(2)
                    if len(hdr) < 2:
                        return
                    opcode = hdr[0] & 0x0F
                    ln = hdr[1] & 0x7F
                    if ln == 126:
                        ln = struct.unpack(">H", sock.recv(2))[0]
                    elif ln == 127:
                        ln = struct.unpack(">Q", sock.recv(8))[0]
                    mask = sock.recv(4) if hdr[1] & 0x80 else b""
                    payload = b""
                    while len(payload) < ln:
                        chunk = sock.recv(ln - len(payload))
                        if not chunk:
                            return
                        payload += chunk
                    if mask:
                        payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
                    if opcode == 0x8:
                        return
                    if opcode == 0x9:  # ping -> pong
                        sock.sendall(bytes([0x8A, len(payload)]) + payload)
                except socket.timeout:
                    sock.sendall(bytes([0x89, 0]))  # keep-alive ping
        except OSError:
            return

    def role(self):
        """The signed-in person's role, from the fake token."""
        token = (self.headers.get("Authorization") or "").rsplit("-", 1)[-1]
        s = next((x for x in STAFF if str(x["id"]) == token), None)
        return s["role"] if s else ""

    def do_GET(self):
        u = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        p = u.path
        if self.headers.get("Upgrade", "").lower() == "websocket":
            return self.websocket()
        with LOCK:
            if p == "/healthz":
                return self.reply(raw="ok desktop-1.0.47 (fake till)", ctype="text/plain")
            if p == "/api/licensing/status":
                return self.reply({"status": "active", "is_blocked": False, "days_remaining": 300})
            if p == "/cashiers":
                return self.reply({"cashiers": STAFF})
            if p == "/categories/active":
                return self.reply({"categories": [{"id": c, "name": n, "slug": n.lower(), "colors": [col], "sort_order": c} for c, n, col in CATEGORIES]})
            if p == "/products":
                return self.reply({"products": PRODUCTS, "pagination": {"current_page": 1, "total_pages": 1, "per_page": 100, "has_next": False}})
            if p == "/payment-methods":
                return self.reply({"methods": METHODS})
            if p == "/orders":
                rows = sorted(ORDERS.values(), key=lambda o: o["created_at"], reverse=True)
                if self.role() == "OPERATOR":
                    rows = [o for o in rows if o["order_origin"] in ("TELEGRAM", "QR") or o["order_type"] == "DELIVERY"]
                if q.get("statuses"):
                    wanted = q["statuses"].split(",")
                    rows = [o for o in rows if o["status"] in wanted]
                if q.get("payment_status") == "PAID":
                    rows = [o for o in rows if o["is_paid"]]
                elif q.get("payment_status") == "UNPAID":
                    rows = [o for o in rows if not o["is_paid"] and o["status"] != "CANCELLED"]
                if q.get("cashier_id"):
                    rows = [o for o in rows if o["cashier"]["id"] == int(q["cashier_id"])]
                return self.reply({"orders": rows, "pagination": {"current_page": 1, "total_pages": 1, "per_page": 100, "has_next": False}})
            if p == "/orders/chef-display":
                return self.reply({"orders": chef_orders()})
            if p == "/orders/client-display":
                proc = [{"id": o["id"], "display_id": o["display_id"]} for o in ORDERS.values() if o["status"] == "PREPARING"]
                fin = [{"id": o["id"], "display_id": o["display_id"]} for o in ORDERS.values() if o["status"] == "READY"]
                return self.reply({"processing": proc, "finished": fin})
            if p.startswith("/orders/"):
                parts = p.strip("/").split("/")
                if len(parts) == 2 and parts[1].isdigit() and int(parts[1]) in ORDERS:
                    return self.reply({"order": ORDERS[int(parts[1])]})
                return self.reply(None, 404, False, "Not found")
            if p == "/shifts/current":
                return self.reply(SHIFT)
            if p.startswith("/api/cashbox/shifts/") and p.endswith("/expenses/"):
                return self.reply(EXPENSES)
            if p == "/api/cashbox/recipients/search/":
                return self.reply({"users": [{"id": s["id"], "name": f"{s['first_name']} {s['last_name']}", "role": s["role"]} for s in STAFF],
                                   "suppliers": [{"id": 1, "name": "Non sexi", "balance": "120000.00"}, {"id": 2, "name": "Go'sht do'koni", "balance": "0.00"}]})
            if p == "/api/cashbox/categories/":
                return self.reply(EXPENSE_CATEGORIES)
            if p == "/api/couriers/":
                return self.reply(COURIERS)
            if p == "/coins/member" and not SHEHIR:
                return self.reply({"phone": "+998901234567", "online": True, "client": {"id": 7, "name": "Aziz Rahimov", "phone": "+998901234567"},
                                   "coins": {"found": True, "phone": "+998901234567", "name": "Aziz Rahimov", "claimed": True, "balance": 1240,
                                             "level": {"index": 2, "code": "gold", "name": "Oltin"}, "effective_level": {"index": 2, "code": "gold", "name": "Oltin"},
                                             "active_gifts": 3, "visit_days_90": 18}})
            if p in ("/clients/lookup",):
                # One saved customer: the demo caller (+998 90 123 45 67).
                phone = "".join(ch for ch in (parse_qs(urlparse(self.path).query).get("phone") or [""])[0] if ch.isdigit())
                if not phone.endswith("901234567"):
                    return self.reply(None, 404, False, "Client not found")
                past = [o for o in ORDERS.values() if o.get("phone_number") == "+998901234567"]
                return self.reply({"client": {"id": 7, "name": "Aziz Rahimov", "phone": "+998901234567"},
                                   "stats": {"order_count": 12, "total_spent": "1240000.00", "last_order_at": now_iso(3 * 24 * 60)},
                                   "orders": past,
                                   "frequent_products": [{"product_id": 101, "name": "Hot Dog mini", "times_ordered": 9, "total_qty": 14},
                                                         {"product_id": 104, "name": "Longer", "times_ordered": 5, "total_qty": 6}]})
            if p == "/clients":
                return self.reply([])
        self.reply(None, 404, False, "Not Found", raw=json.dumps({"success": False, "status": "Not Found", "message": "Not Found"}))

    def do_POST(self):
        self.write("POST")

    def do_PATCH(self):
        self.write("PATCH")

    def do_DELETE(self):
        self.write("DELETE")

    def write(self, method):
        p = urlparse(self.path).path
        b = self.body()
        with LOCK:
            if p == "/auth-login":
                uid = int(b.get("user_id") or 44)
                # Every demo person signs in with 1234 (the real till answers 422).
                if str(b.get("password")) != "1234":
                    return self.reply(None, 422, False, "PIN noto'g'ri")
                for s in STAFF:
                    if s["id"] == uid:
                        s["on_shift"] = True
                SHIFT["user"] = {"id": uid, "name": " ".join([user_for(uid)["first_name"], user_for(uid)["last_name"]])}
                return self.reply({"token": f"fake-token-{uid}", "user": user_for(uid), "active_shift": SHIFT})
            if p == "/auth-logout":
                return self.reply({})
            if p == "/orders/create":
                _next_order[0] += 1
                oid = _next_order[0]
                items = []
                for it in b.get("items", []):
                    pr = PRODUCT_BY_ID.get(it["product_id"])
                    if not pr:
                        continue
                    _next_item[0] += 1
                    items.append({"id": _next_item[0], "product": {"id": pr["id"], "name": pr["name"]}, "product_id": pr["id"], "product_name": pr["name"],
                                  "category_id": pr["category_id"], "quantity": it.get("quantity", 1), "price": pr["price"], "detail": it.get("detail"), "is_ready": False})
                ORDERS[oid] = {"id": oid, "display_id": oid - 1100, "order_type": b.get("order_type", "HALL"), "order_origin": "POS", "status": "PREPARING",
                               "is_paid": False, "phone_number": (b.get("customer") or {}).get("phone"), "delivery_address": b.get("delivery_address"),
                               "description": b.get("order_note"), "total_amount": "0.00", "payments": [], "cashier": {"id": 44, "name": "Dilnoza Karimova"},
                               "items": items, "created_at": now_iso()}
                recompute(ORDERS[oid])
                return self.reply({"order_id": oid, "display_id": oid - 1100})
            parts = p.strip("/").split("/")
            if len(parts) >= 3 and parts[0] == "orders" and parts[1].isdigit():
                o = ORDERS.get(int(parts[1]))
                if not o:
                    return self.reply(None, 404, False, "Order not found")
                verb = "/".join(parts[2:])
                if verb == "pay":
                    o["is_paid"] = True
                    o["paid_at"] = now_iso()
                    o["payments"] = b.get("payments") or [{"method": b.get("payment_method", "CASH"), "amount": o["total_amount"]}]
                    return self.reply({"is_paid": True, "order_id": o["id"], "paid_at": o["paid_at"], "payment_method": b.get("payment_method"),
                                       "total_amount": o["total_amount"], "discount_amount": "0.00"})
                if verb == "cancel":
                    o["status"] = "CANCELLED"
                    return self.reply({})
                if verb == "status":
                    o["status"] = b.get("status", o["status"])
                    return self.reply({})
                if verb == "ready":
                    o["status"] = "READY"
                    for i in o["items"]:
                        i["is_ready"] = True
                    return self.reply({})
                if verb == "add-item":
                    pr = PRODUCT_BY_ID.get(b.get("product_id"))
                    if pr:
                        _next_item[0] += 1
                        o["items"].append({"id": _next_item[0], "product": {"id": pr["id"], "name": pr["name"]}, "product_id": pr["id"], "product_name": pr["name"],
                                           "category_id": pr["category_id"], "quantity": b.get("quantity", 1), "price": pr["price"], "is_ready": False})
                        recompute(o)
                    return self.reply({})
                if parts[2] == "items" and len(parts) >= 4:
                    iid = int(parts[3])
                    if method == "PATCH":
                        for i in o["items"]:
                            if i["id"] == iid:
                                i["quantity"] = b.get("quantity", i["quantity"])
                    elif len(parts) >= 5 and parts[4] in ("ready", "unready"):
                        for i in o["items"]:
                            if i["id"] == iid:
                                i["is_ready"] = parts[4] == "ready"
                    else:
                        o["items"] = [i for i in o["items"] if i["id"] != iid]
                    recompute(o)
                    return self.reply({})
                if verb in ("details", "type"):
                    if "order_type" in b:
                        o["order_type"] = b["order_type"]
                    if "phone_number" in b:
                        o["phone_number"] = b["phone_number"]
                    if "order_note" in b:
                        o["description"] = b["order_note"]
                    if "delivery_address" in b:
                        o["delivery_address"] = b["delivery_address"]
                    return self.reply({})
                return self.reply({})
            if p == "/orders/print-jobs/claim":
                return self.reply({"job": None})
            if p == "/shifts/end":
                SHIFT["status"] = "CLOSED"
                SHIFT["end_time"] = now_iso()
                return self.reply(SHIFT)
            if p.startswith("/api/cashbox/shifts/") and p.endswith("/expenses/"):
                EXPENSES.append({"id": len(EXPENSES) + 1, "amount": str(b.get("amount", "0")), "comment": b.get("comment"), "created_at": now_iso()})
                return self.reply({"id": len(EXPENSES)})
            if p == "/api/cashbox/categories/":
                c = {"id": len(EXPENSE_CATEGORIES) + 1, "name": b.get("name", ""), "sort_order": 99}
                EXPENSE_CATEGORIES.append(c)
                return self.reply(c)
            if p == "/api/couriers/assign":
                return self.reply({})
        self.reply({})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18100
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.daemon_threads = True
    print(f"fake till on http://127.0.0.1:{port}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
