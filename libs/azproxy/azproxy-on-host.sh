#!/usr/bin/env bash
# azproxy-on-host.sh USER@HOST[:PORT] [KEY-FILE]
#
# Proves azproxy on a real Linux server, x86-64 or ARM: installs it and the app runner, deploys a page and a PHP app, rolls a second
# version out to 5 percent and back, starts the services again, asks for an update, and takes everything off again. It checks that every
# program on the server is one for its processor, and that nothing is left at the end but the kept data.
# The server is changed for real, for a few minutes: use a new one, where you sign in as root (or with sudo without a password). It
# stops when azproxy is there already.
# This computer's own folder of azproxy is not used: the files of the try are in a new folder that is named at the end.
#   AZPROXY         the program of this computer (default: built from this checkout)
#   AZPROXY_SERVER  the program for the server (default: the newest signed release, for the processor of the server)
#   RUNNER_FILES    a folder with azrun-TRIPLE, wasmer-TRIPLE and tools (default: the same release)
#   PHP_WEBC        the PHP package that the app is built on (default: the one that the release names)
#   MODE=user       a service of the login without root. The app runner needs root, so the app is left out
set -euo pipefail

if [ $# -lt 1 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi

target="$1"
login="${target%%:*}"
ssh_port=22
case "$target" in *:*) ssh_port="${target##*:}" ;; esac
mode="${MODE:-system}"
case "$mode" in system | user) ;; *) echo "MODE is system or user"; exit 2 ;; esac
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
name=try page=page.azproxy.test app=app.azproxy.test port=18080

base="$(mktemp -d "${TMPDIR:-/tmp}/azproxy-on-host.XXXXXX")"
export AZPROXY_HOME="$base/home"
export AZ_KEYRING=file
installed=no
step() { printf '\n== %s\n' "$1"; }
ok() { printf 'ok    %s\n' "$1"; }
fail() {
  printf 'FAIL  %s\n' "$1"
  [ "$installed" = no ] || printf 'azproxy is still on %s. To take it off: AZPROXY_HOME=%s %s remove %s\n' "$login" "$AZPROXY_HOME" "$azproxy" "$name"
  printf 'The files of this try: %s\n' "$base"
  exit 1
}
trap 'fail "line $LINENO"' ERR

azproxy="${AZPROXY:-}"
if [ -z "$azproxy" ]; then
  (cd "$root" && CARGO_PROFILE_RELEASE_PANIC=unwind cargo build --release -p azlin-azproxy)
  azproxy="$root/target/release/azproxy"
fi
ssh_words=(-o BatchMode=yes -p "$ssh_port")
install_words=(--ssh "$target" --name "$name" --port "$port" --mode "$mode")
if [ $# -ge 2 ]; then
  ssh_words+=(-i "$2")
  install_words+=(--key "$2")
fi
[ -z "${AZPROXY_SERVER:-}" ] || install_words+=(--binary "$AZPROXY_SERVER")
if [ "$mode" = system ]; then
  install_words+=(--runner)
  [ -z "${RUNNER_FILES:-}" ] || install_words+=(--runner-files "$RUNNER_FILES")
fi

# In the mode of a user nothing is asked as root, also where sudo would need no password.
if [ "$mode" = user ]; then as_root='S=""'; else as_root='if [ "$(id -u)" = 0 ]; then S=""; else S="sudo -n"; fi'; fi
on_server() { ssh "${ssh_words[@]}" "$login" "set -eu; $as_root; $1"; }
# asks for a page on the server until it is the one that is wanted: SITE PATH WORDS SECONDS
wait_for() {
  local got="" until=$((SECONDS + $4))
  while [ "$SECONDS" -lt "$until" ]; do
    # drop: no answer yet is a wrong answer, which is asked for again until the time is over
    got="$(on_server "curl -s --max-time 20 -H 'Host: $1' 'http://127.0.0.1:$port$2'" || true)"
    case "$got" in *"$3"*) return 0 ;; esac
    sleep 2
  done
  printf 'the last answer: %.300s\n' "$got"
  return 1
}

if [ "$mode" = system ]; then
  systemctl='$S systemctl' units='azproxy.service azrun.service'
  places='/usr/local/bin/azproxy /usr/local/bin/azrun /usr/local/lib/azrun /etc/azproxy /var/lib/azproxy /var/lib/azrun /etc/systemd/system/azproxy.service /etc/systemd/system/azrun.service'
else
  systemctl='XDG_RUNTIME_DIR=/run/user/$(id -u) systemctl --user' units='azproxy.service'
  places='$HOME/.local/bin/azproxy $HOME/.local/share/azproxy $HOME/.config/azproxy $HOME/.config/systemd/user/azproxy.service'
fi
there() { on_server "for P in $places; do if [ -e \"\$P\" ]; then echo \"\$P\"; fi; done"; }

step "the server"
arch="$(on_server 'uname -m')" # the host key is known here, or this fails: sign in once by hand and compare it
case "$arch" in
  x86_64) machine=3e00 ;;
  aarch64) machine=b700 ;;
  *) fail "no program is made for the processor $arch" ;;
esac
# azproxy wants to hear which host key was compared: the one that this computer's own ssh knows, since the line above signed in with it.
host="${login#*@}"
[ "$ssh_port" = 22 ] || host="[$host]:$ssh_port"
# drop: no key is an empty answer, which the next line refuses
print="$(ssh-keygen -l -F "$host" | grep -i ed25519 | grep -m 1 -o 'SHA256:[A-Za-z0-9+/]*' || true)"
[ -n "$print" ] || fail "no ed25519 key of $host is in ~/.ssh/known_hosts"
install_words+=(--host-key "$print")
[ -z "$(there)" ] || fail "azproxy is there already, so this server is in use: $(there | tr '\n' ' ')"
ok "$login is $arch, $(on_server '. /etc/os-release; echo "$PRETTY_NAME, kernel $(uname -r)"')"
on_server 'if [ "$(systemd-detect-virt 2>/dev/null || true)" = qemu ]; then echo "note  this is a virtual machine: a processor that is emulated is no proof"; fi'

step "install"
installed=yes
"$azproxy" install "${install_words[@]}"
[ -z "$(on_server 'ls -d /tmp/azlin-stage.* 2>/dev/null || true')" ] || fail "the folder of the copy is still in /tmp"
# The two bytes of an ELF file that name its processor, of every program that runs or can be started.
wrong="$(on_server "for P in $places; do [ ! -e \"\$P\" ] || \$S find \"\$P\" -type f -perm -u+x; done | while read -r F; do M=\$(\$S head -c 20 \"\$F\" | od -An -tx1 | tr -d ' \n'); case \"\$M\" in 7f454c46*) case \"\$M\" in *$machine) echo \"ok \$F\" ;; *) echo \"WRONG \$F\" ;; esac ;; esac; done")"
printf '%s\n' "$wrong"
case "$wrong" in *WRONG* | '') fail "a program is for another processor, or none was found" ;; esac
ok "every program is one for $arch"

step "a page, its second version for 5 percent, for everybody, and back"
mkdir "$base/page"
printf '<h1>one</h1>' > "$base/page/index.html"
"$azproxy" deploy "$base/page" --site "$page"
wait_for "$page" / '<h1>one</h1>' 60 || fail "the first version does not answer"
printf '<h1>two</h1>' > "$base/page/index.html"
"$azproxy" deploy "$base/page" --percent 0
sleep 8
wait_for "$page" / '<h1>one</h1>' 5 || fail "the second version was shown before its share"
"$azproxy" deploy --percent 5 --site "$page"
"$azproxy" deploy --percent 100 --site "$page"
wait_for "$page" / '<h1>two</h1>' 60 || fail "the second version is not live"
"$azproxy" rollback --site "$page"
wait_for "$page" / '<h1>one</h1>' 60 || fail "the way back did not give the first version"
ok "deploy, share and way back"

if [ "$mode" = system ]; then
  step "an app: PHP under the runner"
  mkdir "$base/app"
  printf '%s' '<?php $n = 0; for ($i = 0; $i < 200000; $i++) { $n = ($n * 31 + $i) % 1000003; } echo "app ", $n, " php ", PHP_VERSION, " ", strlen(hash("sha256", "x"));' > "$base/app/index.php"
  php=()
  [ -z "${PHP_WEBC:-}" ] || php=(--php-runtime "$PHP_WEBC")
  "$azproxy" deploy "$base/app" --site "$app" ${php[@]+"${php[@]}"}
  # The same sum on this side: a compiler that makes wrong code for this processor would show here.
  sum="$(python3 -c 'n=0
for i in range(200000): n=(n*31+i)%1000003
print(n)')"
  before="$SECONDS"
  wait_for "$app" / "app $sum php " 300 || fail "the app does not answer"
  ok "the app answers after $((SECONDS - before)) s: $(on_server "curl -s -H 'Host: $app' http://127.0.0.1:$port/")"
  caches="$(on_server '$S sh -c "ls /var/lib/azrun/engine-cache"')"
  [ "$caches" = "$arch" ] || fail "the compiled code is not in a folder of $arch alone: $caches"
  ok "compiled code: only for $caches"
fi

step "the services start again"
on_server "$systemctl restart $units"
wait_for "$page" / '<h1>one</h1>' 60 || fail "the page is gone after a new start"
[ "$mode" = user ] || wait_for "$app" / "app $sum php " 120 || fail "the app is gone after a new start"
ok "all is there after a new start"

step "what an update would do"
r=0; said="$("$azproxy" update "$name" --check 2>&1)" || r=$?
printf '%s\n' "$said"
case "$r $said" in
  0\ *) ok "the look for an update" ;;
  *'holds no release key'*) echo "note  not tried: this azproxy was built without the release key, so it can fetch no program" ;;
  *) fail "the look for an update" ;;
esac

step "take one site away, then azproxy"
"$azproxy" site remove "$page" --yes
"$azproxy" remove "$name" --yes
installed=no
left="$(there)"
[ -z "$left" ] || fail "still there: $left"
active="$(on_server "for U in $units; do if $systemctl is-active --quiet \"\$U\"; then echo \"\$U\"; fi; done")"
[ -z "$active" ] || fail "still runs: $active"
kept='/var/backups/azproxy'
[ "$mode" = system ] || kept='$HOME/azproxy-kept'
on_server "echo \"kept  \$(\$S ls -d $kept/* 2>/dev/null | tr '\n' ' ')\""

printf '\nPROVED on %s (%s), mode %s. The files of this try: %s\n' "$login" "$arch" "$mode" "$base"
