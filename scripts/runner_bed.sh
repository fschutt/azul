#!/usr/bin/env bash
# runner_bed.sh: a runner is added in AzWorkspace, with real programs and without a window. For a Linux computer with sshd; no root.
#
#   scripts/runner_bed.sh DIR TOOLSTORE
#
#   DIR        a new folder for the bed: the keys, two releases of azci, the home of the machine
#   TOOLSTORE  a tool store that has the engine and the shell of this azci (AZCI_TOOLS of the machine: a file, a folder)
#
# An sshd of this user on 127.0.0.1 plays the other machine: its home is DIR/box. Two releases of azci are signed with a key of this run. The
# test of apps/workspace (ws_runner_bed_test.rs) installs, lists, asks, updates and removes the machine as the window does, and types the
# line that the window prints into a shell. The last line is RUNNER-BED passed, or the script ends with an error.
set -euo pipefail
export LC_ALL=C
[ $# -eq 2 ] && [ ! -e "$1" ] && [ -e "$2" ] || { echo "usage: scripts/runner_bed.sh NEW-DIR TOOLSTORE" >&2; exit 2; }
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$1" && chmod 700 "$1"
BED="$(cd "$1" && pwd)"; STORE="$(realpath "$2")"
cd "$ROOT"
PORT="${RUNNER_BED_PORT:-22422}"
mkdir -p "$BED/ssh" "$BED/box/.ssh" "$BED/owner" "$BED/second" "$BED/cli"

echo "== the release key of this run, and two releases of azci"
bash libs/azci/release-record.sh key "$BED/key"
AZCI_RELEASE_PUBLIC_KEY="$(cat "$BED/key/release.pub")"; export AZCI_RELEASE_PUBLIC_KEY
export AZCI_COMMIT=aaaaaaaaaaaa
cargo build --locked -p azlin-azci --no-default-features --features metrics-db,mesh
BUILT="${CARGO_TARGET_DIR:-$ROOT/target}/debug/azci"
strip -o "$BED/azci-1" "$BUILT"
# the same program with the name of another commit: a release that differs, without a second build
python3 -I - "$BED/azci-1" "$BED/azci-2" <<'P'
import sys
data = open(sys.argv[1], "rb").read()
assert b"aaaaaaaaaaaa" in data, "the build does not name its commit"
open(sys.argv[2], "wb").write(data.replace(b"aaaaaaaaaaaa", b"bbbbbbbbbbbb"))
P
chmod 755 "$BED/azci-1" "$BED/azci-2"
cp "$BED/azci-1" "$BED/cli/azci"
for n in 1 2; do
  version="$("$BED/azci-$n" --version | awk '{print $2}')"
  printf '%s\n' "$version" > "$BED/version-$n"
  AZLIN_SIGN="$BED/key/azlin_sign" bash libs/azci-tools/install/make-manifest.sh "$BED/source-$n" azci "$version" "$((n + 1))" 'azci --version' "$BED/key/release.secret" "x86_64-linux@x86-64-v2=$BED/azci-$n"
done
[ "$(cat "$BED/version-1")" != "$(cat "$BED/version-2")" ]

echo "== the machine: an sshd of this user"
ssh-keygen -q -t ed25519 -N '' -f "$BED/ssh/host"
ssh-keygen -q -t ed25519 -N '' -f "$BED/ssh/id"
cp "$BED/ssh/id.pub" "$BED/ssh/authorized"
cat > "$BED/ssh/config" <<C
ListenAddress 127.0.0.1
Port $PORT
HostKey $BED/ssh/host
PidFile $BED/ssh/pid
AuthorizedKeysFile $BED/ssh/authorized
StrictModes no
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
SetEnv HOME=$BED/box AZCI_TOOLS=$STORE AZCI_SERVICE=off
C
"$(command -v sshd || echo /usr/sbin/sshd)" -f "$BED/ssh/config" -E "$BED/ssh/log"
printf '#!/bin/sh\nkill "$(cat %s/ssh/pid)"\n' "$BED" > "$BED/stop-sshd.sh"
trap 'if [ -f "$BED/ssh/pid" ]; then sh "$BED/stop-sshd.sh"; fi' EXIT
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -f "$BED/ssh/pid" ] && break; sleep 0.5; done
printf '%s@127.0.0.1\n' "$(id -un)" > "$BED/login"
printf '%s\n' "$PORT" > "$BED/port"
ssh-keygen -lf "$BED/ssh/host.pub" | awk '{print $2}' > "$BED/host-key"

echo "== the window's side"
export AZ_RUNNER_BED="$BED" AZLIN_INSTALL_SOURCE="$BED/source-1" AZCI_TOOLS="$STORE"
unset AZCI_RELEASE_PUBLIC_KEY
cargo test --locked -p azlin-workspace --lib -- --ignored --exact --nocapture ws_mesh_real::ws_runner_bed_test::a_runner_is_installed_listed_asked_updated_and_removed_with_real_programs | tee "$BED/test.txt"
grep -q '^RUNNER-BED passed$' "$BED/test.txt"
