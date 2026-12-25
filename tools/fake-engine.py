#!/usr/bin/env python3
"""A stand-in for the till server's engine (alpha_pos_local's
`AlphaPOS.exe --headless`) on a PC without it: the control API, engine.json
with its phases, the control token, log files and the LAN probe, so the
till's start-up screen, first-run wizard and Settings → Till server can be
developed and screenshot on Linux (README.md, "Testing without a screen").

    python3 tools/fake-engine.py [--headless] [--data DIR]
        [--control-port 18780] [--pos-port 18100] [--udp-port 8768]
        [--phase-seconds 2] [--fail migrating|always:migrating] [--kit shehir|sultan]

Every option also comes from the environment (what the till passes on when
it starts the "engine" itself): ALPHA_POS_ENGINE_DATA, FAKE_ENGINE_CONTROL_PORT,
FAKE_ENGINE_POS_PORT, FAKE_ENGINE_UDP_PORT, FAKE_ENGINE_PHASE_SECONDS,
FAKE_ENGINE_FAIL, FAKE_ENGINE_KIT, FAKE_ENGINE_BRAND_URL. So:

    ALPHA_POS_ENGINE_DATA=/tmp/eng ALPHA_POS_ENGINE_EXE=$PWD/tools/fake-engine.py \\
        ALPHA_POS_ROLE=main ./target/debug/alpha-pos

starts the till as a main till that starts this "engine" (its POS server is
tools/fake-till.py on the POS port, started once the "database" is up).

Phases (engine.json): starting_database -> migrating -> starting_server ->
ready; --fail migrating fails there once (a «Try again» then works),
always:migrating every time. A second start while one runs exits 0 at once,
as the real one does. Nothing listens beyond this PC: the control API and
the POS server are on 127.0.0.1, and the probe is only answered from this PC
(--answer-lan answers the network too). Stop it with Ctrl+C or the control
API's engine_shutdown; engine.json is removed on the way out.
"""

import argparse
import json
import os
import re
import secrets
import signal
import socket
import subprocess
import sys
import threading
import time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
VERSION = "1.0.51"
TZ = timezone(timedelta(hours=5))
MASK = "••••••••"
CODE = re.compile(r"^[A-Z0-9]{4}-[A-Z0-9]{4}-[A-Z0-9]{4}$")


def env(name, default):
    return os.environ.get(name) or default


def parse_args():
    p = argparse.ArgumentParser(description="Fake Alpha POS till server engine")
    p.add_argument("--headless", action="store_true", help="accepted, as the real engine takes it")
    default_data = os.environ.get("ALPHA_POS_ENGINE_DATA") or str(Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "AlphaPOS")
    p.add_argument("--data", default=default_data)
    p.add_argument("--control-port", type=int, default=int(env("FAKE_ENGINE_CONTROL_PORT", 18780)))
    p.add_argument("--pos-port", type=int, default=int(env("FAKE_ENGINE_POS_PORT", 18100)))
    p.add_argument("--udp-port", type=int, default=int(env("FAKE_ENGINE_UDP_PORT", 8768)))
    p.add_argument("--phase-seconds", type=float, default=float(env("FAKE_ENGINE_PHASE_SECONDS", 2)))
    p.add_argument("--fail", default=env("FAKE_ENGINE_FAIL", ""))
    p.add_argument("--kit", default=env("FAKE_ENGINE_KIT", ""))
    p.add_argument("--brand-url", default=env("FAKE_ENGINE_BRAND_URL", ""))
    p.add_argument("--answer-lan", action="store_true")
    return p.parse_args()


ARGS = parse_args()
DATA = Path(ARGS.data)
LOGS = DATA / "logs"
STATE_FILE = DATA / "engine.json"
SAVED = DATA / "fake-engine-state.json"
LOCK = threading.RLock()
STARTED = time.time()


def now_iso(seconds_ago=0):
    return (datetime.now(TZ) - timedelta(seconds=seconds_ago)).isoformat(timespec="seconds")


def log(level, logger, message):
    LOGS.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now(TZ).strftime("%Y-%m-%d %H:%M:%S,%f")[:-3]
    line = f"{stamp} {level} {logger} [{os.getpid()}] {message}\n"
    with LOCK:
        with open(LOGS / "app.log", "a", encoding="utf-8") as f:
            f.write(line)
        if level in ("ERROR", "CRITICAL"):
            with open(LOGS / "error.log", "a", encoding="utf-8") as f:
                f.write(line)
        with open(LOGS / "desktop_boot.log", "a", encoding="utf-8") as f:
            f.write(line)
    sys.stderr.write(line)


def alive(pid):
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
        return stat.rsplit(")", 1)[1].split()[0] not in ("Z", "X")
    except OSError:
        return True


# --- persistent fake configuration (survives a restart, like the real .env) ---------

DEFAULT = {
    "config": {
        "BRANCH_ID": "",
        "DEPLOYMENT_MODE": "local",
        "PORT": str(ARGS.pos_port),
        "LICENSE_CONTROL_CENTER_URL": "https://control.example.invalid/",
        "ALPHA_POS_UPDATE_URL": "https://control.example.invalid/updates",
        "SYNC_ENABLED": "False",
        "CLOUD_SYNC_URL": "",
        "CLOUD_SYNC_TOKEN": "",
        "SUPPORT_TUNNEL_ENABLED": "False",
        "SUPPORT_TUNNEL_HOST": "",
        "SUPPORT_TUNNEL_PORT": "22",
        "SUPPORT_TUNNEL_USER": "alphapos-support",
        "TELEGRAM_BOT_TOKEN": "",
        "TELEGRAM_CHAT_IDS": "",
        "LOCAL_TELEGRAM_AUDIT_ENABLED": "False",
        "LOCAL_TELEGRAM_ORDER_RECORDED_ENABLED": "True",
        "LOCAL_TELEGRAM_ORDER_PAID_ENABLED": "True",
        "LOCAL_TELEGRAM_SHIFT_REPORT_ENABLED": "True",
        "LOCAL_TELEGRAM_SHIFT_REPORT_FORMAT": "TXT",
        "LOCAL_TELEGRAM_AUDIT_BOT_TOKEN": "",
        "LOCAL_TELEGRAM_AUDIT_CHAT_IDS": "",
        "FISCALIZATION_MODE": "off",
        "FISCAL_PROVIDER": "mock",
        "FISCAL_TIN": "",
        "FISCAL_SECRET": "",
    },
    "license": {"status": "UNREGISTERED", "org_name": "", "plan": "", "email": "", "balance": None},
    "fiscal": {"confirmed": 0, "failed": 0},
    "dead": {"order": 2, "shift": 1},
    "version": VERSION,
    "failed_once": False,
}
SECRET_KEYS = {"FISCAL_SECRET", "CLOUD_SYNC_TOKEN", "TELEGRAM_BOT_TOKEN", "LOCAL_TELEGRAM_AUDIT_BOT_TOKEN"}


def load_state():
    try:
        saved = json.loads(SAVED.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        saved = {}
    state = json.loads(json.dumps(DEFAULT))
    for k, v in saved.items():
        if isinstance(v, dict) and isinstance(state.get(k), dict):
            state[k].update(v)
        else:
            state[k] = v
    return state


S = load_state()
RUN = {"phase": "starting_database", "message": "", "till": None, "push": {"state": "idle"}, "update": {}, "tunnel_since": None, "stop": False, "fail_next": "", "gen": 0}
# One boot at a time: a restart that arrives mid-boot ends that boot first.
BOOT = threading.Lock()


def save_state():
    with LOCK:
        SAVED.write_text(json.dumps(S, indent=1), encoding="utf-8")


def truthy(v):
    return str(v).strip().lower() in ("true", "1", "yes", "on")


# --- engine.json ---------------------------------------------------------------------

def write_engine(phase, message="", **handoff):
    """engine.json as 1.0.51 writes it; a restart or an update hands it on
    with `restarting` / `updating` (+ `update_version`) and phase stopping."""
    with LOCK:
        RUN["phase"], RUN["message"] = phase, message
        body = {
            "schema": 1, "pid": os.getpid(), "version": S["version"], "headless": True, "mode": "headless",
            "control_port": ARGS.control_port, "pos_port": ARGS.pos_port,
            "started_at": datetime.fromtimestamp(STARTED, TZ).isoformat(timespec="seconds"),
            "phase": phase, "message": message, "updated_at": now_iso(), **handoff,
        }
        tmp = STATE_FILE.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(body, indent=1), encoding="utf-8")
        tmp.replace(STATE_FILE)
    log("INFO", "desktop.engine", f"phase {phase}{(': ' + message) if message else ''}")


def remove_engine():
    try:
        data = json.loads(STATE_FILE.read_text(encoding="utf-8"))
        if data.get("pid") == os.getpid():
            STATE_FILE.unlink()
    except (OSError, ValueError):
        pass


# --- the POS server: tools/fake-till.py -------------------------------------------------

def start_till():
    cmd = [sys.executable, str(HERE / "fake-till.py"), str(ARGS.pos_port)]
    if ARGS.kit:
        cmd.append(ARGS.kit)
    out = open(LOGS / "fake-till.log", "a", encoding="utf-8")
    RUN["till"] = subprocess.Popen(cmd, stdout=out, stderr=out, start_new_session=True)
    for _ in range(100):
        try:
            with socket.create_connection(("127.0.0.1", ARGS.pos_port), timeout=0.3):
                return True
        except OSError:
            time.sleep(0.1)
    return False


def stop_till():
    till = RUN.get("till")
    if till and till.poll() is None:
        till.terminate()
        try:
            till.wait(5)
        except subprocess.TimeoutExpired:
            till.kill()
    RUN["till"] = None


def boot(gen):
    """The phases, as the real engine goes through them."""
    with BOOT:
        boot_phases(gen)


def boot_phases(gen):
    fail = ARGS.fail
    always = fail.startswith("always:")
    fail_at = fail.split(":", 1)[1] if always else fail
    for phase, message in (("starting_database", "PostgreSQL 16 on port 5433"), ("migrating", "Applying 4 migrations"), ("starting_server", "")):
        if RUN["stop"] or RUN["gen"] != gen:
            return
        write_engine(phase, message)
        time.sleep(ARGS.phase_seconds)
        if RUN["gen"] != gen:
            return
        # A test asked (fake_fail_next), or --fail: this boot fails here.
        asked = RUN["fail_next"] == phase
        if asked or (phase == fail_at and (always or not S.get("failed_once"))):
            RUN["fail_next"] = ""
            S["failed_once"] = True
            save_state()
            log("ERROR", "desktop.boot", f"{phase} failed: could not apply migration 0042_orders_index (disk I/O error)")
            write_engine("failed", "Updating the database failed: disk I/O error (see Details)")
            return
    if not start_till():
        log("ERROR", "desktop.server", f"the POS server did not bind port {ARGS.pos_port}")
        write_engine("failed", f"The POS server could not use port {ARGS.pos_port}")
        return
    write_engine("ready", "")


def restart(reason, updating_to=""):
    log("INFO", "desktop.engine", f"restart asked: {reason}")
    with LOCK:
        RUN["gen"] += 1
        gen = RUN["gen"]
    if updating_to:
        write_engine("stopping", reason, updating=True, update_version=updating_to)
    else:
        write_engine("stopping", reason, restarting=True)
    time.sleep(1)
    # A boot still going notices the new generation and ends; then this one.
    with BOOT:
        stop_till()
        boot_phases(gen)


def shutdown(reason):
    log("INFO", "desktop.engine", f"shutdown asked: {reason}")
    write_engine("stopping", reason)
    RUN["stop"] = True
    stop_till()
    remove_engine()
    os._exit(0)


# --- the control API ------------------------------------------------------------------

def ok(**kw):
    return {"ok": True, **kw}


def no(error, **kw):
    return {"ok": False, "error": error, **kw}


def ready():
    return RUN["phase"] == "ready"


def lan_ip():
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("8.8.8.8", 53))
        ip = s.getsockname()[0]
        s.close()
        return ip
    except OSError:
        return "127.0.0.1"


def entries(source, limit):
    name = "error.log" if source == "error" else "app.log"
    path = LOGS / name
    out = []
    pat = re.compile(r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d[.,]?\d*)\s+(DEBUG|INFO|WARNING|ERROR|CRITICAL)\s+(\S+)\s+(?:\[\d+\]\s+)?(.*)$")
    try:
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            m = pat.match(line)
            if m:
                ts, level, logger, msg = m.groups()
                out.append({"ts": ts, "level": level, "logger": logger, "message": msg})
            elif out:
                out[-1]["message"] += "\n" + line
    except OSError:
        return {"ok": True, "source": source, "path": str(path), "exists": False, "entries": [], "counts": {"total": 0, "error": 0, "warning": 0, "info": 0}}
    out = out[-int(limit or 600):]
    counts = {"total": len(out), "error": sum(e["level"] in ("ERROR", "CRITICAL") for e in out), "warning": sum(e["level"] == "WARNING" for e in out)}
    counts["info"] = counts["total"] - counts["error"] - counts["warning"]
    return ok(source=source, path=str(path), exists=True, entries=out, counts=counts)


def backups_dir():
    d = DATA / "backups"
    d.mkdir(parents=True, exist_ok=True)
    return d


def masked_config():
    cfg = dict(S["config"])
    for k in SECRET_KEYS:
        if cfg.get(k):
            cfg[k] = MASK
    return cfg


def audit_status():
    c = S["config"]
    token = bool(c.get("LOCAL_TELEGRAM_AUDIT_BOT_TOKEN"))
    chats = [x for x in c.get("LOCAL_TELEGRAM_AUDIT_CHAT_IDS", "").split(",") if x.strip()]
    enabled = truthy(c.get("LOCAL_TELEGRAM_AUDIT_ENABLED"))
    state = "disabled" if not enabled else ("ready" if token and chats else "needs_setup")
    return ok(enabled=enabled, order_recorded=truthy(c["LOCAL_TELEGRAM_ORDER_RECORDED_ENABLED"]), order_paid=truthy(c["LOCAL_TELEGRAM_ORDER_PAID_ENABLED"]),
              shift_reports=truthy(c["LOCAL_TELEGRAM_SHIFT_REPORT_ENABLED"]), report_format=c["LOCAL_TELEGRAM_SHIFT_REPORT_FORMAT"],
              token_configured=token, chat_ids=chats, configuration_state=state, pending_count=0 if state == "ready" else 3, retrying_count=0,
              last_sent_at=now_iso(600) if state == "ready" else None, last_error="", worker_alive=True)


def update_status():
    u = RUN["update"]
    return ok(version=S["version"], enabled=True, frozen=True, update_url=S["config"]["ALPHA_POS_UPDATE_URL"], pending=False,
              last_check_at=u.get("checked"), last_check_ok=bool(u.get("checked")), last_check_error=None,
              last_update_at=S.get("updated_at"), last_update_version=S.get("updated_to"), available=u.get("available"),
              history=[{"at": S["updated_at"], "version": S["updated_to"]}] if S.get("updated_at") else [],
              active=u.get("active", False), phase=u.get("phase", "idle"), progress=u.get("progress", 0), message=u.get("message", ""))


def run_update():
    u = RUN["update"]
    target = u.get("available") or "1.0.52"
    for p in range(0, 101, 10):
        u.update(active=True, phase="downloading" if p < 80 else "verifying", progress=p, message=f"Downloading {target}… {p}%")
        time.sleep(0.6)
    u.update(active=False, phase="idle", progress=0, message="", available=None)
    S.update(version=target, updated_at=now_iso(), updated_to=target)
    save_state()
    restart(f"update to {target}", updating_to=target)


def tunnel_status():
    c = S["config"]
    on = truthy(c["SUPPORT_TUNNEL_ENABLED"])
    up = on and RUN["tunnel_since"] and time.time() - RUN["tunnel_since"] > 3
    return ok(enabled=on, configured=True, ready=bool(up), state="ready" if up else ("connecting" if on else "off"),
              db_ready=bool(up), backend_ready=bool(up), db_label="Database reachable" if up else "Waiting", backend_label="Server reachable" if up else "Waiting",
              relay_host="support.example.invalid" if on else "", last_error="")


def full_push():
    p = RUN["push"]
    p.update(state="queueing", queued=0, pending=0)
    for q in range(0, 1201, 300):
        p.update(queued=q)
        time.sleep(0.4)
    p.update(state="pushing")
    for left in range(1200, -1, -200):
        p.update(pending=left)
        time.sleep(0.5)
    p.update(state="done", message="")


def refuse(code, error, **kw):
    return {"ok": False, "code": code, "error": error, **kw}


def setup_from_install_code(code="", role="main", options=None, *_):
    """As 1.0.51 answers it: refusals carry a `code` (its report's list)."""
    code = re.sub(r"[\s_-]", "", str(code)).upper()
    if len(code) != 12 or any(c not in "ABCDEFGHJKLMNPQRSTUVWXYZ23456789" for c in code):
        return refuse("INSTALL_CODE_INVALID", "That is not an install code.")
    code = f"{code[:4]}-{code[4:8]}-{code[8:]}"
    if role not in ("main", "terminal"):
        return refuse("ROLE_INVALID", "role must be main or terminal")
    if not ready():
        return refuse("DATABASE_NOT_READY", "The database is still starting.", retryable=True)
    tenant = {"shehir": "Şehir Cafe", "sultan": "Sultan Tandir"}.get(ARGS.kit, "Smart Food")
    if role == "main" and S["license"]["status"] == "ACTIVE":
        return refuse("ALREADY_REGISTERED", "This till server is already set up.", already_configured=True, tenant={"name": S["license"].get("org_name") or tenant})
    if code.startswith("USED"):
        return refuse("INSTALL_CODE_USED", "This install code was already used.")
    if code.startswith("EXPD"):
        return refuse("INSTALL_CODE_EXPIRED", "This install code has expired.")
    if code.startswith("ZZZZ"):
        return refuse("INSTALL_CODE_UNKNOWN", "No such install code.")
    if code.startswith("RATE"):
        return refuse("RATE_LIMITED", "Too many attempts.", retry_after=60)
    log("INFO", "desktop.install", f"install code for till {(options or {}).get('till_version', '?')}")
    branch = tenant.lower().replace(" ", "-").replace("ş", "s") + "-main"
    c = S["config"]
    c.update(CLOUD_SYNC_URL=f"https://{branch}.example.invalid/api/sync", BRANCH_ID=branch, CLOUD_SYNC_TOKEN=secrets.token_hex(16), SYNC_ENABLED="True")
    S["license"].update(status="ACTIVE", org_name=tenant, plan="Enterprise", email="owner@example.invalid", balance="1250000.00")
    save_state()
    log("INFO", "desktop.install", f"install code {code[:4]}-…: {tenant}, branch {branch}, role {role}")
    answer = ok(role=role, restart_required=True, tenant={"id": 8, "name": tenant}, license={"status": "ACTIVE", "plan": "Enterprise"},
                cloud={"sync_url": c["CLOUD_SYNC_URL"], "branch_id": branch, "sync_enabled": True},
                region={"language": "tr" if ARGS.kit == "sultan" else "uz"}, applied=["license", "cloud", "region"], message="Set up")
    if ARGS.brand_url:
        answer["brand_pack_url"] = ARGS.brand_url
        answer["brand_pack"] = {"url": ARGS.brand_url, "sha256": "", "version": 1}
    return answer


def dispatch(method, args):
    c = S["config"]
    lic = S["license"]
    a = list(args) + [None] * 4
    if method == "fake_fail_next":
        # Only this stand-in has it: the next boot fails at that phase.
        RUN["fail_next"] = str(a[0] or "migrating")
        return ok()
    if method == "engine_info":
        lan = lan_ip()
        local = f"http://127.0.0.1:{ARGS.pos_port}"
        return ok(version=S["version"], data_dir=str(DATA), headless=True, mode="headless", install_mode="one-app", pid=os.getpid(),
                  pos_url=f"http://{lan}:{ARGS.pos_port}" if lan != "127.0.0.1" else local, local_pos_url=local, pos_port=ARGS.pos_port,
                  control_port=ARGS.control_port, started_at=datetime.fromtimestamp(STARTED, TZ).isoformat(timespec="seconds"),
                  hostname=socket.gethostname(), discovery={"port": ARGS.udp_port, "answering": ready()}, stopping=RUN["phase"] == "stopping",
                  phase=RUN["phase"], message=RUN["message"], uptime_s=int(time.time() - STARTED),
                  lan_addresses=[f"http://{lan}:{ARGS.pos_port}"] if lan != "127.0.0.1" else [])
    if method == "engine_shutdown":
        threading.Timer(0.3, shutdown, args=(a[0] or "asked",)).start()
        return ok(stopping=True, restart=False, pid=os.getpid())
    if method == "engine_restart":
        threading.Thread(target=restart, args=(a[0] or "asked",), daemon=True).start()
        return ok(stopping=True, restart=True, pid=os.getpid())
    if method == "setup_from_install_code":
        return setup_from_install_code(*args)
    if method == "server_status":
        return ok(running=ready(), phase="running" if ready() else "starting", desired_running=True, django_ready=ready(), started_at=datetime.fromtimestamp(STARTED, TZ).isoformat(),
                  last_error=None, url=f"http://127.0.0.1:{ARGS.pos_port}", lan_ip=lan_ip(), port=ARGS.pos_port,
                  workers={"sync": {"alive": True, "last_error": None}, "heartbeat": {"alive": True, "last_error": None}, "local_telegram_audit": {"alive": True, "last_error": None}},
                  database={"warning": None, "error": None})
    if method == "test_server_connection":
        return ok(status=200, body="ok") if ready() else no("Server is not running")
    if method == "sync_status":
        on = truthy(c["SYNC_ENABLED"])
        dead = sum(S["dead"].values())
        return ok(sync={"enabled": on, "is_online": on, "last_sync": now_iso(40) if on else None, "last_pull_at": now_iso(70) if on else None,
                        "pending_count": 12 if on else 0, "failed_count": 0, "dead_letter_count": dead, "last_error": None, "last_pull_error": None,
                        "shift_close": {"state": "CLEAR", "clear": True, "pending_count": 0, "conflict_count": 0}})
    if method in ("cloud_sync_now", "cloud_pull", "cloud_test_connection"):
        if not truthy(c["SYNC_ENABLED"]) or not c["CLOUD_SYNC_URL"]:
            return no("Sync not enabled", not_configured=True)
        time.sleep(0.6)
        return ok(reachable=True, url=c["CLOUD_SYNC_URL"], message="reachable")
    if method == "cloud_dead_letters":
        return ok(total=sum(S["dead"].values()), by_model={k: v for k, v in S["dead"].items() if v}, cap=10)
    if method == "cloud_resync_failed":
        n = sum(S["dead"].values())
        S["dead"] = {"order": 0, "shift": 0}
        save_state()
        return ok(requeued=n)
    if method == "cloud_full_push_start":
        if RUN["push"].get("state") not in ("queueing", "pushing"):
            threading.Thread(target=full_push, daemon=True).start()
            time.sleep(0.1)
        return ok(push=dict(RUN["push"]))
    if method == "cloud_full_push_status":
        return ok(push=dict(RUN["push"]))
    if method == "cloud_force_pull":
        return ok(replay_requested=True, will_retry=False)
    if method == "license_status":
        active = lic["status"] == "ACTIVE"
        expires = (datetime.now(TZ) + timedelta(days=23)).isoformat(timespec="seconds") if active else None
        return ok(license={**lic, "expires_at": expires, "last_heartbeat_at": now_iso(300) if active else None, "days_remaining": 23 if active else None,
                           "warn": False, "last_message": "", "control_center_url": c["LICENSE_CONTROL_CENTER_URL"]})
    if method == "license_heartbeat_now":
        if lic["status"] != "ACTIVE":
            return {"ok": False, "status": 304, "data": {}, "error": "This till has no licence yet. Register it on the Licence page first."}
        return {"ok": True, "status": 200, "data": {"success": True}}
    if method == "license_plans":
        return {"ok": True, "status": 200, "data": {"plans": [
            {"id": "starter", "name": "Starter", "price": "290000", "currency": "UZS", "description": "One till, the essentials"},
            {"id": "standard", "name": "Standard", "price": "490000", "currency": "UZS", "description": "Up to 3 tills, cloud sync, kitchen screen"},
            {"id": "enterprise", "name": "Enterprise", "price": "890000", "currency": "UZS", "description": "Unlimited tills, delivery, owner reports"}]}}
    if method == "license_register":
        lic.update(status="ACTIVE", email=a[0] or "", plan=str(a[1] or "Standard").title(), org_name=lic.get("org_name") or "Demo Cafe", balance="0.00")
        save_state()
        return {"ok": True, "status": 201, "data": {"success": True, "message": "Registered"}}
    if method == "license_plan_change":
        return {"ok": True, "status": 201, "data": {"success": True, "message": "Plan change requested"}}
    if method == "license_deactivate":
        lic.update(status="INACTIVE")
        save_state()
        return ok(output="Licence deactivated")
    if method == "db_backup":
        time.sleep(1.5)
        name = f"alphapos-{datetime.now(TZ).strftime('%Y%m%d-%H%M%S')}-manual.dump"
        path = backups_dir() / name
        path.write_bytes(os.urandom(64 * 1024))
        log("INFO", "desktop.backup", f"backup written: {path}")
        return ok(path=str(path), desktop_path=str(Path.home() / "Desktop" / "AlphaPOS backups" / name), bytes=path.stat().st_size, name=name)
    if method == "db_backups":
        rows = []
        for f in sorted(backups_dir().glob("*.dump"), key=lambda p: p.stat().st_mtime, reverse=True):
            rows.append({"path": str(f), "name": f.name, "bytes": f.stat().st_size, "modified": datetime.fromtimestamp(f.stat().st_mtime, TZ).isoformat(timespec="seconds"), "folder": str(f.parent)})
        return ok(backups=rows, folder=str(backups_dir()), desktop_folder="")
    if method == "db_restore":
        if a[1] is not True:
            return no("Confirmation required")
        if not a[0] or not Path(a[0]).exists():
            return no("Backup file not found")
        time.sleep(2)
        log("WARNING", "desktop.backup", f"database restored from {a[0]}")
        return ok(restored=a[0], safety_backup=str(backups_dir() / "safety-before-restore.dump"), safety_desktop_path="")
    if method == "update_status":
        return update_status()
    if method == "check_updates_only":
        time.sleep(0.8)
        RUN["update"].update(checked=now_iso(), available="1.0.52" if S["version"] == VERSION else None)
        return update_status()
    if method == "check_updates_now":
        if not RUN["update"].get("active"):
            RUN["update"].setdefault("available", "1.0.52")
            threading.Thread(target=run_update, daemon=True).start()
            time.sleep(0.1)
        return ok(started=True, **{k: v for k, v in update_status().items() if k != "ok"})
    if method == "support_tunnel_status":
        return tunnel_status()
    if method == "set_support_tunnel_enabled":
        c["SUPPORT_TUNNEL_ENABLED"] = "True" if a[0] else "False"
        RUN["tunnel_since"] = time.time() if a[0] else None
        save_state()
        return tunnel_status()
    if method == "app_logs":
        return entries(a[0] or "app", a[1] or 600)
    if method == "fiscal_status":
        return ok(fiscal={"mode": c["FISCALIZATION_MODE"], "provider": c["FISCAL_PROVIDER"], **S["fiscal"]})
    if method == "fiscal_set_mode":
        if a[0] not in ("off", "mock", "sandbox", "live"):
            return no(f"unknown fiscal mode {a[0]}")
        c["FISCALIZATION_MODE"] = a[0]
        save_state()
        return ok(mode=a[0])
    if method == "fiscal_test":
        S["fiscal"]["confirmed"] += 1
        save_state()
        return ok(fiscal_sign="FAKE" + secrets.token_hex(6).upper(), qr_url="https://ofd.example.invalid/check", fiscal_number="000123", error=None)
    if method == "local_telegram_audit_status":
        return audit_status()
    if method == "save_local_telegram_audit":
        v = a[0] or {}
        keys = {"enabled": "LOCAL_TELEGRAM_AUDIT_ENABLED", "order_recorded": "LOCAL_TELEGRAM_ORDER_RECORDED_ENABLED", "order_paid": "LOCAL_TELEGRAM_ORDER_PAID_ENABLED", "shift_reports": "LOCAL_TELEGRAM_SHIFT_REPORT_ENABLED"}
        for k, env_key in keys.items():
            if k in v:
                c[env_key] = "True" if v[k] else "False"
        if "report_format" in v:
            if str(v["report_format"]).upper() not in ("TXT", "MD"):
                return no("Shift report format must be TXT or MD.")
            c["LOCAL_TELEGRAM_SHIFT_REPORT_FORMAT"] = str(v["report_format"]).upper()
        if "chat_ids" in v:
            c["LOCAL_TELEGRAM_AUDIT_CHAT_IDS"] = ",".join(x.strip() for x in str(v["chat_ids"]).replace(" ", ",").split(",") if x.strip())
        if v.get("bot_token") and v["bot_token"] != MASK:
            if ":" not in v["bot_token"]:
                return no("The bot token does not look like one from @BotFather.")
            c["LOCAL_TELEGRAM_AUDIT_BOT_TOKEN"] = v["bot_token"]
        save_state()
        return audit_status()
    if method == "test_local_telegram_audit":
        if audit_status()["configuration_state"] != "ready":
            return no("Not configured", not_configured=True)
        return ok(sent=1)
    if method == "get_config":
        return ok(config=masked_config(), secret_keys=sorted(SECRET_KEYS))
    if method == "save_config":
        values = a[0] or {}
        changed = []
        for k, v in values.items():
            if k in SECRET_KEYS and v in (MASK, None, ""):
                continue
            if str(c.get(k, "")) != str(v):
                c[k] = str(v)
                changed.append(k)
        save_state()
        live = {"FISCALIZATION_MODE", "CLOUD_SYNC_URL", "CLOUD_SYNC_TOKEN", "BRANCH_ID", "DEPLOYMENT_MODE", "LICENSE_CONTROL_CENTER_URL", "SYNC_ENABLED", "TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_IDS"}
        restart_needed = any(k not in live and not k.startswith(("SUPPORT_TUNNEL_", "LOCAL_TELEGRAM_")) for k in changed)
        log("INFO", "desktop.config", f"saved: {', '.join(changed) or 'nothing'}")
        return ok(changed=sorted(changed), restart_required=restart_needed)
    if method == "admin_credentials":
        return ok(email="admin@alphapos.local", password="fake-Adm1n-2026", set=True)
    if method == "flush_database":
        if a[0] is not True:
            return no("Confirmation required")
        time.sleep(2)
        log("WARNING", "desktop.bridge", "database flushed")
        return ok(message="Database flushed — clean data, same configuration. The admin login was reset (see the Dashboard).")
    if method == "factory_reset":
        if a[0] is not True:
            return no("Confirmation required")
        S.clear()
        S.update(json.loads(json.dumps(DEFAULT)))
        save_state()
        log("WARNING", "desktop.bridge", "factory reset")
        return ok(removed=["pgdata", ".env"], message="All data deleted. Close and reopen Alpha POS to set it up fresh.")
    return None


TOKEN_FILE = DATA / ".control_token"


class Control(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, code, body, ctype="application/json"):
        data = body.encode("utf-8") if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def host_ok(self):
        """The Host must be this PC's own name (DNS rebinding), as the real one checks."""
        host = (self.headers.get("Host") or "").strip().lower()
        name = host.split("]", 1)[0] + "]" if host.startswith("[") else host.rsplit(":", 1)[0]
        return name in ("127.0.0.1", "localhost", "[::1]")

    def do_GET(self):
        if not self.host_ok():
            return self.send(403, '{"error":"forbidden host"}')
        if self.path == "/healthz":
            return self.send(200, "alphapos-control-ok", "text/plain")
        self.send(404, '{"error":"not found"}')

    def do_POST(self):
        if not self.host_ok():
            return self.send(403, '{"error":"forbidden host"}')
        if not self.path.startswith("/api/"):
            return self.send(404, '{"error":"not found"}')
        if self.headers.get("X-Control-Token") != TOKEN:
            return self.send(403, json.dumps({"ok": False, "error": "forbidden"}))
        method = self.path[5:].strip("/")
        n = int(self.headers.get("Content-Length") or 0)
        try:
            args = json.loads(self.rfile.read(n) or b"[]")
            args = args if isinstance(args, list) else [args]
        except ValueError:
            args = []
        try:
            result = dispatch(method, args)
        except Exception as exc:  # noqa: BLE001
            log("ERROR", "desktop.control", f"control api {method} failed: {exc!r}")
            result = {"ok": False, "error": str(exc)}
        if result is None:
            return self.send(404, json.dumps({"ok": False, "error": f"no method {method}"}))
        self.send(200, json.dumps(result, default=str))


def probe_answerer():
    """The LAN probe: `ALPHAPOS?` on UDP 8768, answered while ready."""
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        s.bind(("0.0.0.0", ARGS.udp_port))
    except OSError as e:
        log("WARNING", "desktop.discovery", f"UDP {ARGS.udp_port} is taken ({e}): no LAN probe")
        return
    while True:
        try:
            data, peer = s.recvfrom(256)
        except OSError:
            continue
        if data.strip() != b"ALPHAPOS?" or not ready():
            continue
        if not ARGS.answer_lan and not peer[0].startswith("127."):
            continue
        host = "127.0.0.1" if peer[0].startswith("127.") else lan_ip()
        name = {"shehir": "Şehir Cafe", "sultan": "Sultan Tandir"}.get(ARGS.kit, S["license"].get("org_name") or "Demo Cafe")
        answer = json.dumps({"alphapos": 1, "pos_url": f"http://{host}:{ARGS.pos_port}", "name": name, "version": S["version"]})
        s.sendto(answer.encode("utf-8"), peer)


def main():
    global TOKEN
    DATA.mkdir(parents=True, exist_ok=True)
    LOGS.mkdir(parents=True, exist_ok=True)
    # One engine per PC: a second start while one runs ends at once.
    try:
        other = json.loads(STATE_FILE.read_text(encoding="utf-8"))
        if other.get("pid") and other["pid"] != os.getpid() and alive(int(other["pid"])):
            print(f"fake-engine: already running (pid {other['pid']})", file=sys.stderr)
            sys.exit(0)
    except (OSError, ValueError):
        pass
    if not TOKEN_FILE.exists() or not TOKEN_FILE.read_text().strip():
        TOKEN_FILE.write_text(secrets.token_urlsafe(32) + "\n")
        os.chmod(TOKEN_FILE, 0o600)
    TOKEN = TOKEN_FILE.read_text().strip()
    log("INFO", "desktop.app", f"fake engine {S['version']} starting (headless, data {DATA}, control {ARGS.control_port}, pos {ARGS.pos_port})")
    write_engine("starting_database", "")

    def leave(*_):
        RUN["stop"] = True
        stop_till()
        remove_engine()
        os._exit(0)

    signal.signal(signal.SIGTERM, leave)
    signal.signal(signal.SIGINT, leave)
    srv = ThreadingHTTPServer(("127.0.0.1", ARGS.control_port), Control)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    threading.Thread(target=probe_answerer, daemon=True).start()
    boot(RUN["gen"])
    while True:
        time.sleep(1)
        till = RUN.get("till")
        if ready() and till is not None and till.poll() is not None:
            log("ERROR", "desktop.server", "the POS server stopped by itself")
            write_engine("failed", "The POS server stopped by itself")


TOKEN = ""

if __name__ == "__main__":
    main()
