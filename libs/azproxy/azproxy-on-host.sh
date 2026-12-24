#!/usr/bin/env bash
# azproxy-on-host.sh USER@HOST[:PORT] [KEY-FILE]
#
# Tries azproxy on a Linux computer you own: installs it, makes a network, deploys a page twice, looks at it through the
# proxy, rolls the second version out to 5 percent and back, and takes azproxy off again (remove --uninstall).
# The computer is changed for real, for a few minutes: use a new virtual machine, and one you can sign in to as root (or as
# a user with sudo without a password). This computer's own folder of azproxy is not used: the files of the try are in
# target/azproxy-on-host-HOST, and stay there for you to read.
# The programs are built when they are not given: AZPROXY (this computer) and AZPROXY_SERVER (a static Linux build,
# cargo build --release --target x86_64-unknown-linux-musl -p azlin-azproxy --no-default-features --features server).
# A host key is asked on the terminal the first time, as azproxy install always does.
set -euo pipefail

if [ $# -lt 1 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi

target="$1"
key_args=()
ssh_key=()
if [ $# -ge 2 ]; then
  key_args=(--key "$2")
  ssh_key=(-i "$2")
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
login="${target%%:*}"
ssh_port=22
case "$target" in *:*) ssh_port="${target##*:}" ;; esac

export CARGO_PROFILE_RELEASE_PANIC=unwind # as the programs for servers are built (libs/azproxy/build-servers.sh)
azproxy="${AZPROXY:-}"
if [ -z "$azproxy" ]; then
  (cd "$root" && cargo build --release -p azlin-azproxy)
  azproxy="$root/target/release/azproxy"
fi
server="${AZPROXY_SERVER:-}"
if [ -z "$server" ]; then
  (cd "$root" && rustup target add x86_64-unknown-linux-musl > /dev/null 2>&1 || true)
  (cd "$root" && cargo build --release --target x86_64-unknown-linux-musl -p azlin-azproxy --no-default-features --features server)
  server="$root/target/x86_64-unknown-linux-musl/release/azproxy"
fi

base="$root/target/azproxy-on-host-${login//[^A-Za-z0-9.-]/_}"
mkdir -p "$base/page"
export AZPROXY_HOME="$base/home"
site=try.azproxy.test
name=try
port=18080

on_server() { # a command on the server
  ssh -o BatchMode=yes "${ssh_key[@]}" -p "$ssh_port" "$login" "$@"
}
body() { # what the proxy on the server answers for the site
  on_server "curl -s -H 'Host: $site' http://127.0.0.1:$port/"
}
step() {
  printf '\n== %s\n' "$1"
}

step "install on $target (the host key is asked on this terminal)"
"$azproxy" install --ssh "$target" "${key_args[@]}" --name "$name" --port "$port" --binary "$server"

step "a network of this one server, and the first version"
"$azproxy" network create main "$name"
printf '<h1>one</h1>' > "$base/page/index.html"
printf '{ "format": 3, "site": { "name": "try", "hosts": ["%s"], "kind": "static" } }\n' "$site" > "$base/page/azproxy.json"
"$azproxy" deploy "$base/page" --site "$site" "${key_args[@]}"
sleep 3
test "$(body)" = '<h1>one</h1>' || { echo "the proxy did not answer the first version"; exit 1; }

step "a second version is kept back: visitors still get the first"
printf '<h1>two</h1>' > "$base/page/index.html"
"$azproxy" deploy "$base/page" --percent 0
sleep 3
test "$(body)" = '<h1>one</h1>' || { echo "the second version was shown at once"; exit 1; }
"$azproxy" site list

step "5 percent, then everybody, then the way back"
"$azproxy" deploy --percent 5
"$azproxy" deploy --percent 100
sleep 3
test "$(body)" = '<h1>two</h1>' || { echo "the second version is not live at 100 percent"; exit 1; }
"$azproxy" rollback
sleep 3
test "$(body)" = '<h1>one</h1>' || { echo "the way back did not give the first version"; exit 1; }

step "take azproxy off the server again"
"$azproxy" network remove main "$name"
"$azproxy" remove "$name" --uninstall --yes
echo
echo "done: azproxy was installed, used and taken off. The files of this try are in $base"
