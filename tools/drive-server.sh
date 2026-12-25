#!/bin/sh
# Screenshots of the one-app screens, on Linux, with no display and no real
# till server: the first-run wizard, a main till's start-up and every
# Settings → Server control section, then a terminal that finds that main till.
#
#   tools/drive-server.sh [out dir] [--size 1920x1080 --scale 1.25]
#
# tools/fake-engine.py plays the till server (started by the till itself, as
# AlphaPOS.exe --headless is on Windows) and tools/fake-till.py its POS server.
# Everything lives in a fresh temporary folder and stays on this PC (loopback
# only, discovery included). Build first: cargo build -p alpha-pos.
set -eu
cd "$(dirname "$0")/.."
out=${1:-docs/shots/one-app}
[ $# -gt 0 ] && shift
tmp=$(mktemp -d)
# Whatever happens, the stand-in server goes too (it stops its POS server).
cleanup() {
    pid=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["pid"])' "$tmp/engine/engine.json" 2>/dev/null || true)
    [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
    rm -rf "$tmp"
}
trap cleanup EXIT

export ALPHA_POS_ENGINE_DATA="$tmp/engine"
export ALPHA_POS_ENGINE_EXE="$PWD/tools/fake-engine.py"
export FAKE_ENGINE_CONTROL_PORT=${FAKE_ENGINE_CONTROL_PORT:-18780}
export FAKE_ENGINE_POS_PORT=${FAKE_ENGINE_POS_PORT:-18100}
export FAKE_ENGINE_PHASE_SECONDS=${FAKE_ENGINE_PHASE_SECONDS:-2}
# The stand-in's POS port from the first second (a real server on this PC's
# 8000 must not answer for it), and the first-run wizard all the same.
export ALPHA_POS_SERVER="http://127.0.0.1:$FAKE_ENGINE_POS_PORT"
export ALPHA_POS_ROLE=ask
export ALPHA_POS_DISCOVERY=loopback
export ALPHA_POS_LINK_BIND=127.0.0.1
export ALPHA_POS_LANG=${ALPHA_POS_LANG:-en}
mkdir -p "$out/main" "$out/terminal"
# A stand-in left from an earlier run would answer instead of this one.
for port in "$FAKE_ENGINE_CONTROL_PORT" "$FAKE_ENGINE_POS_PORT"; do
    if python3 -c "import socket, sys; s = socket.socket(); s.settimeout(0.3); sys.exit(0 if s.connect_ex(('127.0.0.1', int(sys.argv[1]))) == 0 else 1)" "$port"; then
        echo "drive-server: something already listens on 127.0.0.1:$port (an earlier fake engine?)" >&2
        exit 1
    fi
done

# A fresh till: no settings yet, so the first-run wizard shows.
XDG_CONFIG_HOME="$tmp/config-main" ./target/debug/alpha-pos --drive-server "$out/main" 43 1234 main "$@"
# Another fresh till on the same network: a terminal.
XDG_CONFIG_HOME="$tmp/config-terminal" ./target/debug/alpha-pos --drive-server "$out/terminal" 43 1234 terminal "$@"

# The till leaves its server running, as on a real main till: stop it.
python3 - "$tmp/engine" "$FAKE_ENGINE_CONTROL_PORT" <<'PY'
import json, sys, urllib.request
data, port = sys.argv[1], sys.argv[2]
token = open(f"{data}/.control_token").read().strip()
req = urllib.request.Request(f"http://127.0.0.1:{port}/api/engine_shutdown", data=b'["drive done"]', headers={"X-Control-Token": token, "Content-Type": "application/json"})
try:
    urllib.request.urlopen(req, timeout=5).read()
except Exception as e:
    print("engine_shutdown:", e)
PY
echo "screenshots in $out"
