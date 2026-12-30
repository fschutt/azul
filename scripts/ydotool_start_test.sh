#!/usr/bin/env bash
# The input service of scripts/ydotool_start.sh can be used by its own user only. Runs with stand-ins for sudo, systemd and ydotool, so it
# needs no root and types nothing anywhere.
set -euo pipefail
[ "$(uname -s)" = Linux ] || { echo "ydotool_start_test: left out, this input service is for Linux"; exit 0; }
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'kill $(cat "$work"/pid.* 2>/dev/null) 2>/dev/null || true; rm -rf "$work"' EXIT
bin="$work/bin"; mkdir -p "$bin"

cat > "$bin/sudo" <<'X'
#!/usr/bin/env bash
echo "sudo $*" >> "$WORK/calls"
[ "$1" = rm ] || exec "$@"
X
cat > "$bin/systemctl" <<'X'
#!/usr/bin/env bash
case "$1" in
  is-active) [ -e "$WORK/active" ] ;;
  stop) rm -f "$WORK/active"; for f in "$WORK"/pid.*; do [ -e "$f" ] && kill "$(cat "$f")" 2>/dev/null; done; true ;;
esac
X
cat > "$bin/systemd-run" <<'X'
#!/usr/bin/env bash
[ ! -e "$WORK/systemd-is-broken" ] || exit 1
while [ $# -gt 0 ]; do case "$1" in -p) shift 2 ;; -*) shift ;; *) break ;; esac; done
touch "$WORK/active"
"$@" > /dev/null 2>&1 &
echo $! > "$WORK/pid.$!"
X
cat > "$bin/ydotoold" <<'X'
#!/usr/bin/env python3
import os, socket, sys, time
path, = (a.split("=", 1)[1] for a in sys.argv if a.startswith("--socket-path="))
rights, = (a.split("=", 1)[1] for a in sys.argv if a.startswith("--socket-perm="))
os.umask(0)
s = socket.socket(socket.AF_UNIX)
s.bind(path + ".new"); s.listen()
os.chmod(path + ".new", int(os.environ.get("OPENS_ITS_SOCKET_WITH", rights), 8))
os.rename(path + ".new", path)
time.sleep(60)
X
cat > "$bin/ydotool" <<'X'
#!/usr/bin/env python3
import os, socket
socket.socket(socket.AF_UNIX).connect(os.environ["YDOTOOL_SOCKET"])
print("Using ydotoold backend")
X
printf '#!/usr/bin/env bash\nexit 1\n' > "$bin/busctl"
chmod +x "$bin"/*

runtime="$work/run"; mkdir -m 0700 "$runtime"
# start VARIABLE=value... : runs the script with these variables beside the usual ones, its words go to $work/said
start() { : > "$work/calls"; env -u XDG_RUNTIME_DIR -u YDOTOOL_SOCKET WORK="$work" PATH="$bin:$PATH" "$@" bash "$here/ydotool_start.sh" > "$work/said" 2>&1; }
red() { echo "ydotool_start_test: $1"; sed 's/^/  | /' "$work/said"; exit 1; }
refuses() { local what=$1; shift; if start "$@"; then red "$what: it started"; fi; }
no_daemon() { [ ! -e "$work/active" ] || red "$1: a daemon runs"; }

refuses "without a folder of the user"
no_daemon "without a folder of the user"
chmod 0755 "$runtime"; refuses "with a folder that others can open" XDG_RUNTIME_DIR="$runtime"; no_daemon "with a folder that others can open"
ln -s "$runtime" "$work/link"; chmod 0700 "$runtime"; refuses "with a link as the folder" XDG_RUNTIME_DIR="$work/link"; no_daemon "with a link as the folder"

touch "$work/systemd-is-broken"
refuses "without systemd-run" XDG_RUNTIME_DIR="$runtime"
[ ! -e "$runtime/azul-ydotool/socket" ] || red "without systemd-run: there is a socket"
rm "$work/systemd-is-broken"

refuses "a daemon that opens its socket for all" XDG_RUNTIME_DIR="$runtime" OPENS_ITS_SOCKET_WITH=0666
no_daemon "a daemon that opens its socket for all"

start XDG_RUNTIME_DIR="$runtime" || red "it does not start"
rights="$(stat -c %a "$runtime/azul-ydotool" "$runtime/azul-ydotool/socket" | tr '\n' ' ')"
[ "$rights" = "700 600 " ] || red "folder and socket have the rights $rights"
asked="$(grep systemd-run "$work/calls")"
case "$asked" in *"--uid=$(id -u) "*"--socket-perm=0600"*) ;; *) red "the daemon runs as somebody else: $asked" ;; esac
grep -q "^export YDOTOOL_SOCKET=$runtime/azul-ydotool/socket$" "$work/said" || red "it does not say where the socket is"

XDG_RUNTIME_DIR="$runtime" YDOTOOL_SOCKET='' python3 "$here/ydotool_input.py" move 1 1 > "$work/said" 2>&1 || red "ydotool_input.py does not find the socket"
if env -u XDG_RUNTIME_DIR -u YDOTOOL_SOCKET python3 "$here/ydotool_input.py" move 1 1 > "$work/said" 2>&1; then red "ydotool_input.py found a socket without a name"; fi
grep -q "start scripts/ydotool_start.sh" "$work/said" || red "ydotool_input.py does not say what to do"
echo "ydotool_start_test: the socket is for its own user only"
