#!/usr/bin/env bash
# network-test.sh: the proof that install.sh ends with a sentence when the network breaks, and when a program hangs.
#
#   bash libs/azci-tools/install/network-test.sh
#
# It runs on Linux and macOS as an ordinary user, with bash, node, python3 and openssl. It makes everything itself:
#   - a source folder with a signed manifest of small stand-in programs, as baseline-test.sh does;
#   - an HTTPS server on 127.0.0.1 with a test certificate. The first part of the address says how the server behaves, for example
#     https://127.0.0.1:PORT/stall/azci/manifest sends half of the file and then keeps the connection open without a word.
# The cases:
#   1. The script itself arrives only in part, cut at the end of every line and at many places inside the lines.
#   2. Another shell than bash runs it (dash, busybox).
#   3. The server stalls, does not answer, cuts, sends without end, or says 404; with curl, GNU wget and the wget of busybox.
#   4. The check tool or the program hangs, and a person stops the script. The processes and the temporary folder are gone after it.
#   5. install.ps1 with pwsh: the cases 1, 3 and 4, and an update over an installed program. NETWORK_TEST_PWSH names the pwsh.
# The limits of 30 and 60 seconds are 2 and 3 seconds in the copy that is tested here, so that the test takes a few minutes.
# NETWORK_TEST_REAL_LIMITS=1 adds one case with the real limits, which takes about two minutes more.
# NETWORK_TEST_BASH names the bash that runs install.sh (the default is the bash of the PATH), for example /bin/bash on a Mac.
#
# The folder of the run is made under TMPDIR and stays, so that the output of each case can be read.
# Last line: RESULT | network test | pass, or FAIL with the number of failed checks.
set -uo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/azlin-network-test.XXXXXX")" || exit 2
BASH_UNDER_TEST="${NETWORK_TEST_BASH:-$(command -v bash)}"
SERVER_PID=""
PASS=0
FAIL=0
SKIP=0
CASES=0
LAST_OUT=""

ok() { PASS=$((PASS + 1)); printf 'ok    %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL  %s\n' "$*"; }
skip() { SKIP=$((SKIP + 1)); printf 'SKIP  %s\n' "$*"; }
section() { printf '\n== %s\n' "$*"; }
show() { sed 's/^/        | /' "$1" | head -n 30; }
check() {
  local name="$1"
  shift
  if "$@" > /dev/null 2>&1; then ok "$name"; else bad "$name"; fi
}
cleanup() {
  if [ -n "$SERVER_PID" ]; then kill "$SERVER_PID" 2> /dev/null || true; fi # drop: the server may have ended by itself
}
trap cleanup EXIT

# run_case NAME WANT_CODE WANT_TEXT MOST_SECONDS COMMAND...: the command must end within MOST_SECONDS with WANT_CODE, and its output
# must hold WANT_TEXT.
run_case() {
  local name="$1" want="$2" text="$3" most="$4" rc=0 from="$SECONDS" took
  shift 4
  CASES=$((CASES + 1))
  LAST_OUT="$WORK/out.$CASES"
  "$@" > "$LAST_OUT" 2>&1 || rc=$?
  took=$((SECONDS - from))
  if [ "$rc" != "$want" ]; then
    bad "$name: exit $rc, wanted $want"
    show "$LAST_OUT"
  elif ! grep -qF -- "$text" "$LAST_OUT"; then
    bad "$name: the output lacks '$text'"
    show "$LAST_OUT"
  elif [ "$took" -gt "$most" ]; then
    bad "$name: it took $took seconds, more than $most"
  else
    ok "$name (exit $rc, $took s)"
    grep '^azlin install: .*(exit' "$LAST_OUT" | sed 's/^/        | /'
  fi
}

for tool in node python3 openssl; do
  command -v "$tool" > /dev/null 2>&1 || { echo "network-test.sh: $tool is missing" >&2; exit 2; }
done
echo "install.sh runs with: $("$BASH_UNDER_TEST" --version | sed -n 1p)"

# ---- the stand-ins ----
mkdir -p "$WORK/files" "$WORK/tmp" "$WORK/www/good/azci"
printf '#!/bin/sh\necho "verified (stand-in)"\n' > "$WORK/files/azlin-verify"
printf '#!/bin/sh\nprintf "stand-in signature\\n" > "$4"\n' > "$WORK/files/azlin_sign"
printf 'stand-in secret\n' > "$WORK/files/secret"
{
  printf '#!/bin/sh\necho "azci 0.0.0-test"\nexit 0\n'
  # Some size, so that half of the program is a real part of it.
  head -c 150000 /dev/urandom | od -An -tx1
} > "$WORK/files/program"
# A program that hangs and has started another process, whose number it writes down.
printf '#!/bin/sh\nsleep 600 &\necho $! > "%s/hanging.pid"\nwait\n' "$WORK" > "$WORK/files/hangs"
chmod 755 "$WORK"/files/*
head -c 2624 /dev/urandom | od -An -tx1 | tr -d ' \n' > "$WORK/files/key.txt"

PLATFORM=aarch64-linux
fill() { # fill OUT CHECK_TOOL: install.sh for the check tool, with short limits
  bash "$HERE/fill.sh" "$HERE/install.sh" "$1.real" azci "$WORK/files/key.txt" https://example.invalid/install "$PLATFORM=$2" > "$WORK/fill.log" 2>&1 || { bad "fill.sh"; show "$WORK/fill.log"; exit 1; }
  sed -e 's/--speed-time 30/--speed-time 2/' -e 's/--connect-timeout 20/--connect-timeout 2/' -e 's/--timeout=30/--timeout=2/' \
    -e 's/-T 30/-T 2/' -e 's/limited 60 /limited 3 /' "$1.real" > "$1"
}
source_of() { # source_of FOLDER CHECK_TOOL PROGRAM
  cp "$2" "$1/azlin-verify-$PLATFORM"
  AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$1" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" "$PLATFORM=$3" > "$WORK/make.log" 2>&1 || { bad "make-manifest.sh"; show "$WORK/make.log"; exit 1; }
}
rmdir "$WORK/www/good/azci"
source_of "$WORK/www/good" "$WORK/files/azlin-verify" "$WORK/files/program"
mkdir "$WORK/www/hangs" "$WORK/www/verify-hangs"
source_of "$WORK/www/hangs" "$WORK/files/azlin-verify" "$WORK/files/hangs"
source_of "$WORK/www/verify-hangs" "$WORK/files/hangs" "$WORK/files/program"
fill "$WORK/install.sh" "$WORK/files/azlin-verify"
fill "$WORK/install-verify-hangs.sh" "$WORK/files/hangs"
check "the tested copy has the short limits" bash -c "[ \"\$(diff '$WORK/install.sh.real' '$WORK/install.sh' | grep -c '^>')\" = 6 ]"

DESTS=0
next_dest() {
  DESTS=$((DESTS + 1))
  DEST="$WORK/dest.$DESTS"
}
install() { # install SCRIPT SOURCE [ENV=VALUE...]
  local script="$1" src="$2"
  shift 2
  env AZLIN_INSTALL_SOURCE="$src" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM="$PLATFORM" TMPDIR="$WORK/tmp" "$@" "$BASH_UNDER_TEST" "$script"
}
nothing_left() { [ -z "$(ls -A "$WORK/tmp")" ]; }
not_installed() { [ ! -e "$DEST/azci" ] && [ ! -e "$DEST/.azci.new" ] && [ ! -e "$DEST/.azci.serial" ]; }

section "a good install, from a file and from a pipe"
next_dest
run_case "from a file" 0 "Installed azci" 20 install "$WORK/install.sh" "$WORK/www/good"
check "  the program is in place" cmp -s "$WORK/files/program" "$DEST/azci"
piped() { # piped BYTES: the first BYTES bytes of the script through a pipe
  head -c "$1" "$WORK/install.sh" | env AZLIN_INSTALL_SOURCE="$WORK/www/good" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM="$PLATFORM" TMPDIR="$WORK/tmp" "$BASH_UNDER_TEST"
}
SIZE="$(wc -c < "$WORK/install.sh" | tr -d ' ')"
next_dest
run_case "from a pipe" 0 "Installed azci" 20 piped "$SIZE"
check "  the temporary folder is empty again" nothing_left

section "the script arrives only in part"
# The places: the end of each line and one byte before it, every 211th byte, and each byte of the last 60.
# The last line is "main < /dev/null". A script that ends right after the word main has arrived in all its parts, and it installs.
CUTS="$(awk '{ n += length($0) + 1; print n - 1; print n }' "$WORK/install.sh"; seq 211 211 "$SIZE"; seq $((SIZE - 60)) $((SIZE - 1)))"
CUTS="$(printf '%s\n' "$CUTS" | sort -n -u)"
FIRST_LINE="$(sed -n 1p "$WORK/install.sh" | wc -c | tr -d ' ')"
WHOLE_FROM="$(($(grep -b '^main < /dev/null$' "$WORK/install.sh" | cut -d: -f1) + 4))"
TRIED=0
WRONG=0
SENTENCES=0
next_dest
for cut in $CUTS; do
  [ "$cut" -gt "$FIRST_LINE" ] && [ "$cut" -lt "$WHOLE_FROM" ] || continue
  TRIED=$((TRIED + 1))
  if piped "$cut" > "$WORK/cut.out" 2>&1; then
    WRONG=$((WRONG + 1))
    [ "$WRONG" -gt 5 ] || { echo "        | cut at $cut: exit 0"; show "$WORK/cut.out"; }
  elif grep -qF "the download of this script broke off" "$WORK/cut.out"; then
    SENTENCES=$((SENTENCES + 1))
  elif ! grep -qiE 'unexpected (end of file|EOF)' "$WORK/cut.out"; then
    WRONG=$((WRONG + 1))
    [ "$WRONG" -gt 5 ] || { echo "        | cut at $cut: no sentence"; show "$WORK/cut.out"; }
  fi
done
if [ "$WRONG" = 0 ] && [ "$TRIED" -gt 500 ]; then ok "$TRIED cuts: each one ends with an exit status other than 0 ($SENTENCES with the sentence of the script, the others inside its first group with the message of bash)"; else bad "$WRONG of $TRIED cuts"; fi
check "  no cut installed a file" not_installed
for cut in "$WHOLE_FROM" "$((WHOLE_FROM + 5))" "$((WHOLE_FROM + 9))"; do
  piped "$cut" > "$WORK/cut.out" 2>&1
  code=$?
  if [ "$code" = 0 ]; then
    if grep -qF "Installed azci" "$WORK/cut.out"; then ok "a cut inside the last line, at $cut: installed, exit 0"; else bad "a cut inside the last line, at $cut: exit 0 without an install"; fi
  else
    ok "a cut inside the last line, at $cut: exit $code"
  fi
done

section "another shell than bash"
next_dest
for shell in dash "busybox sh"; do
  if command -v "${shell%% *}" > /dev/null 2>&1; then
    # $shell is two words for busybox.
    # shellcheck disable=SC2086
    run_case "$shell, from a file" 2 "needs bash" 5 $shell "$WORK/install.sh"
    # shellcheck disable=SC2016
    run_case "$shell, from a pipe" 2 "needs bash" 5 bash -c 'cat "$1" | $2; exit "${PIPESTATUS[1]}"' - "$WORK/install.sh" "$shell"
  else
    skip "$shell is not on this machine"
  fi
done

# ---- the server ----
cat > "$WORK/serve.py" << 'PY'
import http.server, os, ssl, sys, threading, time
root, cert, key, port_file = sys.argv[1:5]
seen, lock = {}, threading.Lock()
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        way, _, name = self.path.lstrip("/").partition("/")
        folder = way if os.path.isdir(os.path.join(root, way)) else "good"
        with lock:
            seen[self.path] = seen.get(self.path, 0) + 1
            count = seen[self.path]
        if way == "silent":
            time.sleep(600)
        with open(os.path.join(root, folder, name), "rb") as file:
            data = file.read()
        if way == "late" and name.startswith("azci/azci-"):
            way = "stall"
        if way == "late-cut" and name.startswith("azci/azci-"):
            way = "cut"
        if way == "missing":
            self.send_error(404)
            return
        self.send_response(200)
        if way != "endless":
            self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if way == "stall":
            self.wfile.write(data[: len(data) // 2])
            self.wfile.flush()
            time.sleep(600)
        elif way == "cut" or (way == "cut-once" and count == 1):
            self.wfile.write(data[: len(data) // 2])
            self.wfile.flush()
            self.connection.unwrap()
        elif way == "endless":
            while True:
                self.wfile.write(b"x" * 65536)
        else:
            self.wfile.write(data)
        self.close_connection = True
class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True
    def handle_error(self, request, address):
        pass
server = Server(("127.0.0.1", 0), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
with open(port_file + ".new", "w") as file:
    file.write(str(server.server_address[1]))
os.rename(port_file + ".new", port_file)
server.serve_forever()
PY
cat > "$WORK/tls.cnf" << 'EOF_CNF'
[req]
distinguished_name = name
x509_extensions = ext
prompt = no
[name]
CN = localhost
[ext]
subjectAltName = DNS:localhost,IP:127.0.0.1
basicConstraints = critical,CA:TRUE
EOF_CNF
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$WORK/tls.key" -out "$WORK/tls.crt" -days 2 -config "$WORK/tls.cnf" > "$WORK/tls.log" 2>&1 || { bad "openssl made no test certificate"; show "$WORK/tls.log"; }
python3 -I "$WORK/serve.py" "$WORK/www" "$WORK/tls.crt" "$WORK/tls.key" "$WORK/port" > "$WORK/serve.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  [ -s "$WORK/port" ] && break
  sleep 0.2
done
[ -s "$WORK/port" ] || { bad "the server did not start"; show "$WORK/serve.log"; }
URL="https://127.0.0.1:$(cat "$WORK/port")"
printf 'ca_certificate = %s\n' "$WORK/tls.crt" > "$WORK/wgetrc"

# tools_of NAME...: a folder with the tools that install.sh uses and with NAME, so that the script finds no other downloader.
tools_of() {
  local dir="$WORK/bin-$1" tool path
  mkdir -p "$dir"
  for tool in awk sed head tail tr cut cat mktemp rm mkdir chmod cp mv uname date sha256sum shasum wc dirname sleep sh env grep; do
    path="$(command -v "$tool")" && ln -sf "$path" "$dir/$tool"
  done
  case "$1" in
    busybox) ln -sf "$(command -v busybox)" "$dir/wget" ;;
    *) ln -sf "$(command -v "$1")" "$dir/$1" ;;
  esac
  printf '%s' "$dir"
}
for tool in curl wget busybox; do
  section "a server that breaks off, with ${tool/busybox/the wget of busybox}"
  if ! command -v "$tool" > /dev/null 2>&1; then
    skip "$tool is not on this machine"
    continue
  fi
  if [ "$tool" = wget ] && ! wget --help 2>&1 | grep -c -- --https-only > /dev/null; then
    skip "wget is not GNU wget here"
    continue
  fi
  BIN="$(tools_of "$tool")"
  WAY=("PATH=$BIN" "CURL_CA_BUNDLE=$WORK/tls.crt" "WGETRC=$WORK/wgetrc")
  next_dest
  run_case "a good server" 0 "Installed azci" 20 install "$WORK/install.sh" "$URL/good" "${WAY[@]}"
  check "  the program is in place" cmp -s "$WORK/files/program" "$DEST/azci"
  next_dest
  run_case "the server stalls in the middle of the manifest" 3 "download failed" 60 install "$WORK/install.sh" "$URL/stall" "${WAY[@]}"
  run_case "the server takes the request and does not answer" 3 "download failed" 60 install "$WORK/install.sh" "$URL/silent" "${WAY[@]}"
  run_case "the server stalls in the middle of the program" 3 "download failed" 60 install "$WORK/install.sh" "$URL/late" "${WAY[@]}"
  run_case "the server cuts every file in the middle" 3 "download failed" 60 install "$WORK/install.sh" "$URL/cut" "${WAY[@]}"
  run_case "the server cuts the program in the middle" 3 "download failed" 60 install "$WORK/install.sh" "$URL/late-cut" "${WAY[@]}"
  run_case "the server sends without end" 3 "download failed" 60 install "$WORK/install.sh" "$URL/endless" "${WAY[@]}"
  run_case "the server has no such file" 3 "download failed" 60 install "$WORK/install.sh" "$URL/missing" "${WAY[@]}"
  check "  not one of these installed a file" not_installed
  next_dest
  run_case "the server cuts each file once, and the second try is good" 0 "Installed azci" 60 install "$WORK/install.sh" "$URL/cut-once" "${WAY[@]}"
  check "  the program is in place" cmp -s "$WORK/files/program" "$DEST/azci"
  check "  the temporary folder is empty again" nothing_left
  # The server counts the requests of each address, and the next tool needs a first cut again, so a new server starts.
  kill "$SERVER_PID" 2> /dev/null
  wait "$SERVER_PID" 2> /dev/null
  rm -f "$WORK/port"
  python3 -I "$WORK/serve.py" "$WORK/www" "$WORK/tls.crt" "$WORK/tls.key" "$WORK/port" > "$WORK/serve.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 50); do
    [ -s "$WORK/port" ] && break
    sleep 0.2
  done
  URL="https://127.0.0.1:$(cat "$WORK/port")"
done

section "a program that hangs"
gone() { # gone PID_FILE: the process is there no longer, or it is dead and waits for its parent (state Z)
  local pid state
  pid="$(cat "$1")" || return 1
  state="$(ps -o stat= -p "$pid" 2> /dev/null)"
  case "$state" in
    '' | Z*) return 0 ;;
    *) return 1 ;;
  esac
}
next_dest
run_case "the program hangs at --version" 2 "gave no answer to --version within a minute" 20 install "$WORK/install.sh" "$WORK/www/hangs"
check "  the process that it had started is gone" gone "$WORK/hanging.pid"
check "  it was not installed" not_installed
rm -f "$WORK/hanging.pid"
run_case "the check tool hangs" 2 "azlin-verify gave no answer within a minute" 20 install "$WORK/install-verify-hangs.sh" "$WORK/www/verify-hangs"
check "  the process that it had started is gone" gone "$WORK/hanging.pid"
check "  the temporary folder is empty again" nothing_left

section "a person stops the script while a program runs"
for signal in INT TERM HUP; do
  rm -f "$WORK/hanging.pid"
  # A background process of a script ignores SIGINT, so python3 starts the script here, with every signal as in a terminal.
  python3 -I - "$signal" "$BASH_UNDER_TEST" "$WORK/install.sh.real" "$WORK/www/hangs" "$DEST" "$PLATFORM" "$WORK/tmp" "$WORK/hanging.pid" > "$WORK/stop.out" 2>&1 << 'PY'
import os, signal, subprocess, sys, time
name, bash, script, source, dest, platform, tmp, pid_file = sys.argv[1:]
env = dict(os.environ, AZLIN_INSTALL_SOURCE=source, AZLIN_INSTALL_DIR=dest, AZLIN_INSTALL_PLATFORM=platform, TMPDIR=tmp)
def usual():
    for one in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(one, signal.SIG_DFL)
child = subprocess.Popen([bash, script], env=env, preexec_fn=usual, start_new_session=True)
until = time.time() + 15
while not os.path.exists(pid_file) and time.time() < until:
    time.sleep(0.05)
time.sleep(0.3)
# The terminal sends the signal to the script and to the programs in its group, for example the sleep that it waits for.
os.killpg(child.pid, getattr(signal, "SIG" + name))
print("ended with", child.wait(timeout=10))
sys.exit(0 if child.returncode != 0 else 1)
PY
  code=$?
  if [ "$code" = 0 ]; then ok "SIG$signal: $(tail -n 1 "$WORK/stop.out")"; else bad "SIG$signal"; show "$WORK/stop.out"; fi
  check "  the program and the process it had started are gone" gone "$WORK/hanging.pid"
  check "  the temporary folder is empty again" nothing_left
done
check "no install was left behind" not_installed

section "install.ps1"
PWSH="${NETWORK_TEST_PWSH:-$(command -v pwsh || true)}" # drop: without it the part for PowerShell is counted as left out
if [ -z "$PWSH" ]; then
  skip "pwsh is not on this machine"
else
  echo "install.ps1 runs with: PowerShell $("$PWSH" -NoProfile -Command '$PSVersionTable.PSVersion.ToString()')"
  PS_PLATFORM=aarch64-windows
  fill_ps() { # fill_ps OUT CHECK_TOOL: install.ps1 for the check tool, with short limits
    bash "$HERE/fill.sh" "$HERE/install.ps1" "$1.real" azci "$WORK/files/key.txt" https://example.invalid/install "$PS_PLATFORM=$2" > "$WORK/fill.log" 2>&1 || { bad "fill.sh install.ps1"; show "$WORK/fill.log"; }
    sed -e 's/\$silence = 30000/$silence = 2000/' -e "s/'--version' 60 /'--version' 3 /" -e 's/\$verifyArguments 60 /$verifyArguments 3 /' "$1.real" > "$1"
  }
  source_ps() { # source_ps FOLDER CHECK_TOOL PROGRAM
    mkdir -p "$1"
    cp "$2" "$1/azlin-verify-$PS_PLATFORM.exe"
    AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$1" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" "$PS_PLATFORM=$3" > "$WORK/make.log" 2>&1 || { bad "make-manifest.sh for $PS_PLATFORM"; show "$WORK/make.log"; }
  }
  fill_ps "$WORK/install.ps1" "$WORK/files/azlin-verify"
  fill_ps "$WORK/install-verify-hangs.ps1" "$WORK/files/hangs"
  check "the tested copy has the short limits" bash -c "[ \"\$(diff '$WORK/install.ps1.real' '$WORK/install.ps1' | grep -c '^>')\" = 3 ]"
  # The server takes the files from the folder "good" for every way of behaving.
  kill "$SERVER_PID" 2> /dev/null
  wait "$SERVER_PID" 2> /dev/null
  source_ps "$WORK/www-ps/good" "$WORK/files/azlin-verify" "$WORK/files/program"
  source_ps "$WORK/www-ps/hangs" "$WORK/files/azlin-verify" "$WORK/files/hangs"
  source_ps "$WORK/www-ps/verify-hangs" "$WORK/files/hangs" "$WORK/files/program"
  rm -f "$WORK/port"
  python3 -I "$WORK/serve.py" "$WORK/www-ps" "$WORK/tls.crt" "$WORK/tls.key" "$WORK/port" > "$WORK/serve.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 50); do
    [ -s "$WORK/port" ] && break
    sleep 0.2
  done
  URL="https://127.0.0.1:$(cat "$WORK/port")"
  install_ps() { # install_ps SCRIPT SOURCE
    env AZLIN_INSTALL_SOURCE="$2" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM="$PS_PLATFORM" SSL_CERT_FILE="$WORK/tls.crt" TMPDIR="$WORK/tmp" "$PWSH" -NoProfile -NonInteractive -File "$1"
  }
  next_dest
  run_case "a good install, from a folder" 0 "Installed azci" 30 install_ps "$WORK/install.ps1" "$WORK/www-ps/good"
  run_case "from a folder with file://, over the installed one" 0 "Installed azci" 30 install_ps "$WORK/install.ps1" "file://$WORK/www-ps/good"
  check "  the program is in place" cmp -s "$WORK/files/program" "$DEST/azci.exe"
  check "  the file that was moved aside is gone" bash -c "[ -z \"\$(ls -A '$DEST' | grep old)\" ]"
  # A folder in the place of the program cannot be replaced by a file, so the step after the move aside is tried with a program that
  # an earlier install left: .azci.old-1.
  printf 'left\n' > "$DEST/.azci.old-1"
  run_case "again, with a file that an earlier install moved aside" 0 "Installed azci" 30 install_ps "$WORK/install.ps1" "$WORK/www-ps/good"
  check "  that file is gone too" test ! -e "$DEST/.azci.old-1"
  next_dest
  run_case "a good server" 0 "Installed azci" 30 install_ps "$WORK/install.ps1" "$URL/good"
  next_dest
  run_case "the server stalls in the middle of the manifest" 3 "the server sent no data for 30 seconds" 60 install_ps "$WORK/install.ps1" "$URL/stall"
  run_case "the server takes the request and does not answer" 3 "download failed" 60 install_ps "$WORK/install.ps1" "$URL/silent"
  run_case "the server stalls in the middle of the program" 3 "the server sent no data for 30 seconds" 60 install_ps "$WORK/install.ps1" "$URL/late"
  run_case "the server cuts every file in the middle" 3 "download failed" 60 install_ps "$WORK/install.ps1" "$URL/cut"
  run_case "the server sends without end" 3 "the file is larger than" 60 install_ps "$WORK/install.ps1" "$URL/endless"
  run_case "the server has no such file" 3 "404" 60 install_ps "$WORK/install.ps1" "$URL/missing"
  check "  not one of these installed a file" bash -c "[ ! -e '$DEST/azci.exe' ] && [ ! -e '$DEST/.azci.new' ]"
  run_case "the server cuts each file once, and the second try is good" 0 "Installed azci" 60 install_ps "$WORK/install.ps1" "$URL/cut-once"
  next_dest
  rm -f "$WORK/hanging.pid"
  run_case "the program hangs at --version" 2 "gave no answer to --version within a minute" 30 install_ps "$WORK/install.ps1" "$WORK/www-ps/hangs"
  check "  the process that it had started is gone" gone "$WORK/hanging.pid"
  rm -f "$WORK/hanging.pid"
  run_case "the check tool hangs" 2 "azlin-verify gave no answer within a minute" 30 install_ps "$WORK/install-verify-hangs.ps1" "$WORK/www-ps/verify-hangs"
  check "  the process that it had started is gone" gone "$WORK/hanging.pid"
  check "  no file was installed" bash -c "[ ! -e '$DEST/azci.exe' ]"
  # The script arrives only in part: PowerShell reads all of it first and refuses a text without its last line.
  cat > "$WORK/cuts.ps1" << 'EOF_PS'
$text = [System.IO.File]::ReadAllText($env:CUT_SCRIPT).TrimEnd("`n")
$places = @(1..60) + @(60..($text.Length - 1) | Where-Object { $_ % 97 -eq 0 -or $text[$_] -eq "`n" }) + @(($text.Length - 60)..($text.Length - 1))
$wrong = 0
foreach ($place in $places) {
  $part = $text.Substring(0, $place)
  try { [void][scriptblock]::Create($part); $wrong++; Write-Host ('no error for a cut at ' + $place) } catch { }
}
[void][scriptblock]::Create($text)
Write-Host ('' + $places.Count + ' cuts, ' + $wrong + ' without an error')
exit [int]($wrong -ne 0)
EOF_PS
  run_case "the script arrives only in part" 0 " 0 without an error" 120 env CUT_SCRIPT="$WORK/install.ps1" "$PWSH" -NoProfile -File "$WORK/cuts.ps1"
  tail -n 1 "$LAST_OUT" | sed 's/^/        | /'
  head -c 20000 "$WORK/install.ps1" > "$WORK/install-part.ps1"
  # shellcheck disable=SC2016
  run_case "half of the script through iex" 1 "Missing closing" 30 env PART="$WORK/install-part.ps1" "$PWSH" -NoProfile -NonInteractive -Command 'Get-Content -Raw -LiteralPath $env:PART | Invoke-Expression'
fi

if [ "${NETWORK_TEST_REAL_LIMITS:-}" = 1 ]; then
  section "the real limits"
  next_dest
  run_case "the server stalls in the middle of the manifest" 3 "download failed" 300 install "$WORK/install.sh.real" "$URL/stall" CURL_CA_BUNDLE="$WORK/tls.crt" WGETRC="$WORK/wgetrc"
fi

printf '\n%s passed, %s failed, %s skipped\n' "$PASS" "$FAIL" "$SKIP"
printf 'the folder of this run: %s\n' "$WORK"
if [ "$FAIL" = 0 ]; then
  printf 'RESULT | network test | pass\n'
else
  printf 'RESULT | network test | FAIL %s\n' "$FAIL"
  exit 1
fi
