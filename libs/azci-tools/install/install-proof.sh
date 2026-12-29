#!/usr/bin/env bash
# install-proof.sh: the proof of the install scripts. It runs on a GitHub runner, never on a developer machine
# (it installs the package musl-tools when it is missing, and builds the check tool). On another test machine, where the package is
# there already, INSTALL_PROOF_HERE=1 starts it; it installs no package there.
#
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/install/install-proof.sh' --lineage azci-install
#   scripts/remote.sh run <branch> windows-2022 'bash libs/azci-tools/install/install-proof.sh' --lineage azci-install
#
# What it does:
#   1. Static checks: bash -n, shellcheck (errors fail), ASCII only, none of the commands the source gate refuses,
#      hosts.json.
#   2. Builds the check tool azlin_verify and the signer azlin_sign from azlin-crypto (no new crate, the lock file is
#      not touched). On Linux static (musl), on Windows for the host.
#   3. Makes a TEST key (the release key is the owner's and never comes near this proof), a signed manifest of two fake
#      programs, and fills the install scripts for that key.
#   4. Installs from a local folder (the first source of the scripts) and from a local HTTPS server (the second source:
#      the same fetch code as tools.azlin.io, with a test certificate), and shows that every kind of change is refused:
#      a changed program, size, manifest, signature, check tool, key, program name; and every exit status.
#   5. Runs install.ps1 the same way: on Linux with pwsh, on Windows with Windows PowerShell 5.1.
#   6. The serial rules, for both scripts: a lower serial is refused, an equal one reinstalls, a higher one updates,
#      a manifest without a serial installs only on a fresh system, a serial file with anything but 1 to 20 digits is
#      refused, 10 is higher than 9, and a failed install leaves the serial file as it was.
#   7. azlin_sign: keygen looks at both paths first and leaves no secret behind; sign refuses a secret key file that
#      others can read (Linux; Windows has no such mode) and an existing signature file.
#
# The manifests of this proof are of format 1 (one file for each platform). The files of format 2, one for each processor level, are
# the proof of baseline-test.sh. A network that breaks and a program that hangs are the proof of network-test.sh.
#
# Last line: RESULT | install proof | pass, or FAIL with the number of failed checks.
set -uo pipefail
export LC_ALL=C

if [ -z "${GITHUB_ACTIONS:-}" ] && [ "${INSTALL_PROOF_HERE:-}" != 1 ]; then
  echo "install-proof.sh: this proof runs on a GitHub runner, or on a test machine with INSTALL_PROOF_HERE=1" >&2
  exit 2
fi

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
cd "$ROOT" || exit 2
WORK="$(mktemp -d "${TMPDIR:-/tmp}/azlin-install-proof.XXXXXX")" || exit 2
SERVER_PID=""

PASS=0
FAIL=0
SKIP=0
CASES=0
DESTS=0
LAST_OUT=""
DEST=""

ok() { PASS=$((PASS + 1)); printf 'ok    %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL  %s\n' "$*"; }
skip() { SKIP=$((SKIP + 1)); printf 'SKIP  %s\n' "$*"; }
note() { printf '      %s\n' "$*"; }
section() { printf '\n== %s\n' "$*"; }
show() { sed 's/^/        | /' "$1" | head -n 30; }

cleanup() {
  if [ -n "$SERVER_PID" ]; then kill "$SERVER_PID" 2> /dev/null || true; fi
}
trap cleanup EXIT

# check NAME COMMAND...: ok when the command succeeds.
check() {
  local name="$1"
  shift
  if "$@" > /dev/null 2>&1; then ok "$name"; else bad "$name"; fi
}

# run_case NAME WANT_CODE WANT_TEXT COMMAND...: the command must exit with WANT_CODE and its output
# (stdout and stderr) must hold WANT_TEXT; "-" means no text. The output is kept in LAST_OUT.
run_case() {
  local name="$1" want="$2" text="$3" rc=0
  shift 3
  CASES=$((CASES + 1))
  LAST_OUT="$WORK/out.$CASES"
  "$@" > "$LAST_OUT" 2>&1 || rc=$?
  if [ "$rc" != "$want" ]; then
    bad "$name: exit $rc, wanted $want"
    show "$LAST_OUT"
    return 1
  fi
  if [ "$text" != "-" ] && ! grep -qF -- "$text" "$LAST_OUT"; then
    bad "$name: the output lacks '$text'"
    show "$LAST_OUT"
    return 1
  fi
  ok "$name (exit $rc)"
  return 0
}

next_dest() {
  DESTS=$((DESTS + 1))
  DEST="$WORK/dest.$DESTS"
}
last_line_is() { [ "$(tail -n 1 "$LAST_OUT")" = "$1" ]; }
nothing_installed() { [ ! -e "$DEST/azci" ] && [ ! -e "$DEST/azci.exe" ] && [ ! -e "$DEST/.azci.new" ]; }
flip_first_byte() { printf 'X' | dd of="$1" bs=1 count=1 conv=notrunc 2> /dev/null; }
variant() { cp -R "$SRC" "$WORK/v-$1"; }
native() {
  if command -v cygpath > /dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}
sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# ---- the platform of this runner ----
case "$(uname -s)" in
  Linux)
    case "$(uname -m)" in
      x86_64) ARCH=x86_64; OTHER_ARCH=aarch64 ;;
      aarch64) ARCH=aarch64; OTHER_ARCH=x86_64 ;;
      *) echo "install-proof.sh: unsupported processor $(uname -m)" >&2; exit 2 ;;
    esac
    OS=linux
    EXE=""
    TRIPLE="$ARCH-unknown-linux-musl"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    ARCH=x86_64
    OTHER_ARCH=aarch64
    OS=windows
    EXE=".exe"
    TRIPLE=""
    ;;
  *)
    echo "install-proof.sh: this proof covers Linux and Windows runners; macOS is not covered" >&2
    exit 2
    ;;
esac
PLATFORM="$ARCH-$OS"
OTHER_PLATFORM="$OTHER_ARCH-$OS"
note "runner: $PLATFORM ($(uname -sm)), work folder $WORK"

# ---- 1. static checks ----
section "static checks"
SHELL_FILES=("$HERE/install.sh" "$HERE/fill.sh" "$HERE/make-manifest.sh" "$HERE/install-proof.sh" "$HERE/baseline-test.sh" "$HERE/network-test.sh")
for f in "${SHELL_FILES[@]}"; do
  if bash -n "$f" 2> "$WORK/syntax.log"; then ok "bash -n $(basename "$f")"; else bad "bash -n $(basename "$f")"; show "$WORK/syntax.log"; fi
done
if command -v shellcheck > /dev/null 2>&1; then
  if shellcheck -S error "${SHELL_FILES[@]}" > "$WORK/shellcheck.log" 2>&1; then ok "shellcheck: no errors"; else bad "shellcheck: errors"; show "$WORK/shellcheck.log"; fi
  if ! shellcheck -S warning "${SHELL_FILES[@]}" > "$WORK/shellcheck-warn.log" 2>&1; then
    note "shellcheck warnings (not a failure):"
    show "$WORK/shellcheck-warn.log"
  fi
else
  skip "shellcheck is not installed on this runner"
fi
ALL_FILES=("$HERE/install.sh" "$HERE/install.ps1" "$HERE/fill.sh" "$HERE/make-manifest.sh" "$HERE/install-proof.sh" "$HERE/hosts.json"
  "$ROOT/libs/crypto/examples/azlin_verify.rs" "$ROOT/libs/crypto/examples/azlin_sign.rs")
if grep -nP '[^\x00-\x7F]' "${ALL_FILES[@]}" > "$WORK/ascii.log" 2>&1; then bad "ASCII only: a file has other characters"; show "$WORK/ascii.log"; else ok "ASCII only in the eight new files"; fi
FORBIDDEN=0
for f in install.sh install.ps1 fill.sh make-manifest.sh; do
  if grep -vE '^[[:space:]]*#' "$HERE/$f" | grep -nwE 'say|afplay|sudo' > "$WORK/forbidden.log"; then
    bad "$f uses say, afplay or sudo"
    show "$WORK/forbidden.log"
    FORBIDDEN=1
  fi
done
[ "$FORBIDDEN" = 0 ] && ok "no say, afplay or sudo in the install scripts"
if command -v python3 > /dev/null 2>&1; then
  if python3 -I -c '
import json, re, sys
data = json.load(open(sys.argv[1]))
assert data["format"] == 1
assert data["hosts"] == {"ci.azlin.io": "azci", "proxy.azlin.io": "azproxy"}, data["hosts"]
for program in data["hosts"].values():
    assert re.fullmatch(r"[a-z0-9-]+", program), program
assert data["tools_source"].startswith("https://"), data["tools_source"]
' "$HERE/hosts.json" > "$WORK/hosts.log" 2>&1; then ok "hosts.json: two hosts, one program each, https tools source"; else bad "hosts.json"; show "$WORK/hosts.log"; fi
else
  skip "hosts.json is not read: no python3"
fi
PWSH=""
if [ "$OS" = linux ]; then
  command -v pwsh > /dev/null 2>&1 && PWSH="pwsh"
  PS_RUN=(pwsh -NoProfile -NonInteractive -File)
  PS_PLATENV="AZLIN_INSTALL_PLATFORM=$PLATFORM"
else
  command -v powershell.exe > /dev/null 2>&1 && PWSH="powershell.exe"
  PS_RUN=(powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File)
  PS_PLATENV="AZLIN_PROOF_UNUSED=1"
fi
if [ -n "$PWSH" ]; then
  PS_FILE="$(native "$HERE/install.ps1")" PS_PARSE='$e = $null; $t = $null; [void][System.Management.Automation.Language.Parser]::ParseFile($env:PS_FILE, [ref]$t, [ref]$e); if ($e.Count -gt 0) { $e | ForEach-Object { Write-Host $_.Message }; exit 1 }; exit 0'
  export PS_FILE
  if "$PWSH" -NoProfile -NonInteractive -Command "$PS_PARSE" > "$WORK/psparse.log" 2>&1; then ok "install.ps1 parses ($("$PWSH" -NoProfile -NonInteractive -Command '$PSVersionTable.PSVersion.ToString()' 2> /dev/null | tr -d '\r'))"; else bad "install.ps1 does not parse"; show "$WORK/psparse.log"; fi
else
  skip "install.ps1 is not parsed: no PowerShell on this runner"
fi

# ---- 2. the check tool and the signer ----
section "build: azlin_verify and azlin_sign (azlin-crypto, no new crate)"
export CARGO_TARGET_DIR="$WORK/target"
export CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
BUILD_ARGS=()
BIN_DIR="$CARGO_TARGET_DIR/release/examples"
if [ "$OS" = linux ]; then
  rustup target add "$TRIPLE" > "$WORK/rustup.log" 2>&1 || { bad "rustup target add $TRIPLE"; show "$WORK/rustup.log"; }
  if ! command -v musl-gcc > /dev/null 2>&1; then
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
      sudo apt-get install -y musl-tools > "$WORK/apt.log" 2>&1 || { bad "apt-get install musl-tools"; show "$WORK/apt.log"; }
    else
      bad "musl-gcc is missing (the package musl-tools)"
    fi
  fi
  BUILD_ARGS=(--target "$TRIPLE")
  BIN_DIR="$CARGO_TARGET_DIR/$TRIPLE/release/examples"
fi
if cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_verify --example azlin_sign ${BUILD_ARGS[@]+"${BUILD_ARGS[@]}"} > "$WORK/build.log" 2>&1; then
  ok "cargo build --release --locked (Cargo.lock untouched)"
else
  bad "cargo build of azlin_verify and azlin_sign"
  tail -n 40 "$WORK/build.log"
  echo "RESULT | install proof | FAIL (the build)"
  exit 1
fi
VERIFY="$BIN_DIR/azlin_verify$EXE"
SIGN="$BIN_DIR/azlin_sign$EXE"
check "the two programs exist" test -x "$VERIFY" -a -x "$SIGN"
note "azlin_verify: $(wc -c < "$VERIFY" | tr -d ' ') bytes, sha256 $(sha256_of "$VERIFY") (measured, this run)"
note "azlin_sign: $(wc -c < "$SIGN" | tr -d ' ') bytes (measured, this run)"
if [ "$OS" = linux ]; then
  if ! command -v readelf > /dev/null 2>&1; then
    skip "static link not checked: no readelf"
  elif [ "$(readelf -d "$VERIFY" 2> /dev/null | grep -c NEEDED)" != 0 ] || [ "$(readelf -l "$VERIFY" 2> /dev/null | grep -c INTERP)" != 0 ]; then
    bad "azlin_verify is not static"
    readelf -d "$VERIFY" 2>&1 | head -n 8
  else
    ok "azlin_verify is static: no needed library, no interpreter"
  fi
fi

# ---- 3. a test key, a signed manifest, filled scripts ----
section "test key, signed manifest, filled scripts (a test key only; the release key is the owner's)"
run_case "azlin_sign keygen (test key)" 0 "made a key pair: suite 3" "$SIGN" keygen "$WORK/test.secret" "$WORK/test.pub"
run_case "azlin_sign keygen (second key, for the wrong-key tests)" 0 "made a key pair: suite 3" "$SIGN" keygen "$WORK/other.secret" "$WORK/other.pub"
run_case "azlin_sign keygen refuses to overwrite a key" 2 "exists" "$SIGN" keygen "$WORK/test.secret" "$WORK/test.pub"
run_case "azlin_sign keygen refuses when only the public file exists" 2 "exists" "$SIGN" keygen "$WORK/new.secret" "$WORK/test.pub"
check "azlin_sign keygen left no secret key file behind" test ! -e "$WORK/new.secret"
run_case "azlin_sign keygen refuses one file for both" 2 "same file" "$SIGN" keygen "$WORK/same.key" "$WORK/same.key"
check "azlin_sign keygen made no file for both" test ! -e "$WORK/same.key"
if [ "$OS" = linux ]; then
  check "azlin_sign keygen makes the secret key file mode 600" test "$(stat -c %a "$WORK/test.secret")" = 600
fi
check "the public key is 5,248 hex digits (suite 3)" test "$(tr -d ' \r\n' < "$WORK/test.pub" | wc -c | tr -d ' ')" = 5248
# Two programs that answer --version, as azci and azproxy do: the install scripts run a program once before they install it.
for name in fake other; do
  printf 'fn main() {\n    println!("azci 0.0.0-proof, the %s program");\n}\n' "$name" > "$WORK/$name.rs"
  rustc -O -o "$WORK/$name-program" "$WORK/$name.rs" > "$WORK/rustc.log" 2>&1 || { bad "rustc $name.rs"; show "$WORK/rustc.log"; }
done
mkdir -p "$WORK/empty"
: > "$WORK/afile"

SRC="$WORK/source"
mkdir -p "$SRC"
cp "$VERIFY" "$SRC/azlin-verify-$PLATFORM$EXE"
cp "$VERIFY" "$SRC/azlin-verify-$OTHER_PLATFORM$EXE"
for program in azci azproxy; do
  AZLIN_MANIFEST_FORMAT=1 AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$SRC" "$program" 0.0.0-proof 5 "$program --help" "$WORK/test.secret" "$PLATFORM=$WORK/fake-program" > "$WORK/make.log" 2>&1 \
    && ok "make-manifest.sh: $program (serial 5)" || { bad "make-manifest.sh: $program"; show "$WORK/make.log"; }
done
run_case "make-manifest.sh refuses to overwrite a manifest" 2 "never overwrites" env AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$SRC" azci 0.0.0-proof 5 "x" "$WORK/test.secret" "$PLATFORM=$WORK/fake-program"
run_case "make-manifest.sh refuses to run without a serial" 2 "serial" env AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$WORK/mm-none" azci 0.0.0-proof "azci --help" "$WORK/test.secret" "$PLATFORM=$WORK/fake-program"
run_case "make-manifest.sh refuses a serial that is not digits" 2 "serial" env AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$WORK/mm-none" azci 0.0.0-proof 7x "azci --help" "$WORK/test.secret" "$PLATFORM=$WORK/fake-program"
run_case "make-manifest.sh refuses a serial of 21 digits" 2 "serial" env AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$WORK/mm-none" azci 0.0.0-proof 123456789012345678901 "azci --help" "$WORK/test.secret" "$PLATFORM=$WORK/fake-program"
check "make-manifest.sh made nothing for those three" test ! -e "$WORK/mm-none"
note "manifest of azci:"
sed 's/^/        | /' "$SRC/azci/manifest"

HELPER_ARGS=("$PLATFORM=$SRC/azlin-verify-$PLATFORM$EXE" "$OTHER_PLATFORM=$SRC/azlin-verify-$OTHER_PLATFORM$EXE")
TOOLS_URL="https://tools.example.invalid/install"
fill_into() { # fill_into TEMPLATE OUT PROGRAM KEY_FILE
  bash "$HERE/fill.sh" "$1" "$2" "$3" "$4" "$TOOLS_URL" "${HELPER_ARGS[@]}" > "$WORK/fill.log" 2>&1 || { bad "fill.sh $2"; show "$WORK/fill.log"; }
}
fill_into "$HERE/install.sh" "$SRC/install.sh" azci "$WORK/test.pub"
fill_into "$HERE/install.ps1" "$SRC/install.ps1" azci "$WORK/test.pub"
fill_into "$HERE/install.sh" "$WORK/install-otherkey.sh" azci "$WORK/other.pub"
fill_into "$HERE/install.ps1" "$WORK/install-otherkey.ps1" azci "$WORK/other.pub"
fill_into "$HERE/install.sh" "$WORK/install-noprogram.sh" - "$WORK/test.pub"
fill_into "$HERE/install.ps1" "$WORK/install-noprogram.ps1" - "$WORK/test.pub"
check "fill.sh leaves __PROGRAM__ for the server when it is given -" grep -q '__PROGRAM__' "$WORK/install-noprogram.sh"
check "fill.sh fills the other platforms with none" grep -q '"none"' "$SRC/install.sh"
run_case "fill.sh refuses a key file that is not a key" 2 "public key" bash "$HERE/fill.sh" "$HERE/install.sh" "$WORK/short.sh" azci "$HERE/hosts.json" "$TOOLS_URL"
check "fill.sh wrote nothing for it" test ! -e "$WORK/short.sh"

# Sources for the serial rules: a folder with a signed manifest of azci at a serial, and the check tool.
make_source() { # make_source NAME SERIAL PROGRAM_FILE
  local dir="$WORK/src-$1"
  mkdir -p "$dir"
  cp "$SRC/azlin-verify-$PLATFORM$EXE" "$dir/"
  AZLIN_MANIFEST_FORMAT=1 AZLIN_SIGN="$SIGN" bash "$HERE/make-manifest.sh" "$dir" azci 0.0.0-proof "$2" "azci --help" "$WORK/test.secret" "$PLATFORM=$3" > "$WORK/make.log" 2>&1 \
    || { bad "make-manifest.sh for the source $1"; show "$WORK/make.log"; }
}
resign() { # resign FROM TO SED_SCRIPT: a copy of a source with its manifest edited and signed again with the test key
  cp -R "$WORK/src-$1" "$WORK/src-$2"
  sed "$3" "$WORK/src-$1/azci/manifest" > "$WORK/src-$2/azci/manifest.new"
  mv "$WORK/src-$2/azci/manifest.new" "$WORK/src-$2/azci/manifest"
  mv "$WORK/src-$2/azci/manifest.sig" "$WORK/src-$2/azci/manifest.sig.old"
  "$SIGN" sign "$WORK/test.secret" "$WORK/src-$2/azci/manifest" "$WORK/src-$2/azci/manifest.sig" > "$WORK/resign.log" 2>&1 \
    || { bad "signing the source $2 again"; show "$WORK/resign.log"; }
}
make_source s4 4 "$WORK/other-program"
make_source s6 6 "$WORK/fake-program"
make_source s7bad 7 "$WORK/fake-program"
flip_first_byte "$WORK/src-s7bad/azci/azci-$PLATFORM$EXE"
make_source s9 9 "$WORK/other-program"
make_source s10 10 "$WORK/fake-program"
resign s6 noserial '/^serial /d'
resign s6 badserial 's/^serial .*/serial x1/'
cp -R "$WORK/src-s6" "$WORK/src-s6tamper"
sed 's/^serial .*/serial 0/' "$WORK/src-s6/azci/manifest" > "$WORK/src-s6tamper/azci/manifest.new"
mv "$WORK/src-s6tamper/azci/manifest.new" "$WORK/src-s6tamper/azci/manifest"
check "the manifest of the source s6 has the serial line" grep -q '^serial 6$' "$WORK/src-s6/azci/manifest"
check "the manifest without a serial has none" test "$(grep -c '^serial ' "$WORK/src-noserial/azci/manifest")" = 0

inst() { # inst KIND NAME WANT_CODE WANT_TEXT SOURCE DEST: the installer of KIND (sh or ps) from SOURCE into DEST
  local kind="$1" name="$2" want="$3" text="$4" source="$5" dest="$6"
  if [ "$kind" = sh ]; then
    run_case "$kind: $name" "$want" "$text" env AZLIN_INSTALL_SOURCE="$source" AZLIN_INSTALL_DIR="$dest" bash "$SRC/install.sh"
  else
    run_case "$kind: $name" "$want" "$text" env "$PS_PLATENV" AZLIN_INSTALL_SOURCE="$(native "$source")" AZLIN_INSTALL_DIR="$(native "$dest")" "${PS_RUN[@]}" "$(native "$SRC/install.ps1")"
  fi
}
prove_serial() { # prove_serial KIND: the serial rules, in one install folder after the other
  local k="$1" d prog sf
  next_dest
  d="$DEST"
  prog="$d/azci$EXE"
  sf="$d/.azci.serial"
  inst "$k" "the first install (serial 5) writes the serial file" 0 "Installed azci" "$SRC" "$d"
  check "$k: the serial file holds 5" test "$(cat "$sf")" = 5
  inst "$k" "the same serial again is a reinstall" 0 "Installed azci" "$SRC" "$d"
  inst "$k" "a higher serial (6) is an update" 0 "Installed azci" "$WORK/src-s6" "$d"
  check "$k: the serial file holds 6" test "$(cat "$sf")" = 6
  inst "$k" "a lower serial (4) is refused" 4 "lower than the installed serial 6" "$WORK/src-s4" "$d"
  check "$k: after the refusal the program is still the old one" cmp -s "$WORK/fake-program" "$prog"
  check "$k: after the refusal the serial file still holds 6" test "$(cat "$sf")" = 6
  inst "$k" "a manifest without a serial over a serial install is refused" 4 "has no serial" "$WORK/src-noserial" "$d"
  check "$k: the serial file still holds 6 after that" test "$(cat "$sf")" = 6
  inst "$k" "a failed install (changed program, serial 7) leaves the serial file" 4 "sha256" "$WORK/src-s7bad" "$d"
  check "$k: the serial file still holds 6 after a failed install" test "$(cat "$sf")" = 6
  inst "$k" "a manifest whose serial was edited after signing" 4 "signature of the manifest is not good" "$WORK/src-s6tamper" "$d"
  printf 'abc\n' > "$sf"
  inst "$k" "letters in the serial file are refused" 4 "something else than a serial" "$WORK/src-s6" "$d"
  check "$k: the file with letters is left as it is" test "$(cat "$sf")" = abc
  printf '123456789012345678901\n' > "$sf"
  inst "$k" "a serial file of 21 digits is refused" 4 "something else than a serial" "$WORK/src-s6" "$d"
  : > "$sf"
  inst "$k" "an empty serial file is refused" 4 "something else than a serial" "$WORK/src-s6" "$d"
  printf '9\n' > "$sf"
  inst "$k" "serial 10 is higher than 9 (a number, not text)" 0 "Installed azci" "$WORK/src-s10" "$d"
  check "$k: the serial file holds 10" test "$(cat "$sf")" = 10
  inst "$k" "serial 9 is lower than 10" 4 "lower than the installed serial 10" "$WORK/src-s9" "$d"
  printf '99999999999999999999\n' > "$sf"
  inst "$k" "a serial of 20 digits is compared as a number" 4 "lower than the installed serial" "$WORK/src-s10" "$d"
  next_dest
  d="$DEST"
  inst "$k" "a manifest without a serial installs on a fresh system" 0 "Installed azci" "$WORK/src-noserial" "$d"
  check "$k: it writes no serial file" test ! -e "$d/.azci.serial"
  next_dest
  d="$DEST"
  inst "$k" "a manifest whose serial is not digits is refused" 4 "serial that is not digits" "$WORK/src-badserial" "$d"
  check "$k: nothing is installed after it" test ! -e "$d/azci$EXE"
}

# ---- the check tool alone ----
section "azlin_verify"
KEY="$(tr -d ' \r\n' < "$WORK/test.pub")"
OTHER_KEY="$(tr -d ' \r\n' < "$WORK/other.pub")"
M="$SRC/azci/manifest"
SIG="$SRC/azci/manifest.sig"
run_case "verifies the manifest" 0 "verified: suite 3" "$VERIFY" "$KEY" "$M" "$SIG"
run_case "refuses another key" 1 "not verified" "$VERIFY" "$OTHER_KEY" "$M" "$SIG"
sed 's/^version .*/version 9.9.9/' "$M" > "$WORK/manifest.changed"
run_case "refuses a changed manifest" 1 "not verified" "$VERIFY" "$KEY" "$WORK/manifest.changed" "$SIG"
head -c 100 "$SIG" > "$WORK/sig.short"
run_case "refuses a short signature file" 1 "signature set" "$VERIFY" "$KEY" "$M" "$WORK/sig.short"
run_case "the signature of another manifest is refused" 1 "not verified" "$VERIFY" "$KEY" "$M" "$SRC/azproxy/manifest.sig"
run_case "a key that is not hex is a bad argument" 2 "not hex" "$VERIFY" "zz" "$M" "$SIG"
run_case "a missing file is a bad argument" 2 "os error 2" "$VERIFY" "$KEY" "$WORK/none" "$SIG"
run_case "a wrong number of arguments is a bad argument" 2 "usage" "$VERIFY" "$KEY"
run_case "azlin_sign sign refuses to overwrite a signature file" 2 "exists" "$SIGN" sign "$WORK/test.secret" "$M" "$SIG"
if [ "$OS" = linux ]; then
  cp "$WORK/test.secret" "$WORK/loose.secret"
  chmod 644 "$WORK/loose.secret"
  run_case "azlin_sign sign refuses a secret key file that others can read" 2 "chmod 600" "$SIGN" sign "$WORK/loose.secret" "$M" "$WORK/loose.sig"
  check "azlin_sign sign made no signature for it" test ! -e "$WORK/loose.sig"
  chmod 600 "$WORK/loose.secret"
  run_case "azlin_sign sign takes the same file at mode 600" 0 "signed" "$SIGN" sign "$WORK/loose.secret" "$M" "$WORK/loose.sig"
  run_case "the signature it made verifies" 0 "verified: suite 3" "$VERIFY" "$KEY" "$M" "$WORK/loose.sig"
fi
if grep -rqF "$(od -An -tx1 -N32 "$WORK/test.secret" | tr -d ' \n')" "$WORK"/out.* 2> /dev/null; then bad "an output file holds the start of the secret key"; else ok "no output so far holds the start of the secret key"; fi

# ---- 4. install.sh ----
if [ "$OS" = linux ]; then
  section "install.sh from a local folder"
  PROGFILE="azci-$PLATFORM"
  next_dest
  run_case "installs from the folder next to the script" 0 "Installed azci 0.0.0-proof" env AZLIN_INSTALL_DIR="$DEST" bash "$SRC/install.sh"
  check "the last line is the next command" last_line_is "Next: azci --help"
  check "the installed program is the one of the manifest" cmp -s "$WORK/fake-program" "$DEST/azci"
  check "the installed program is executable" test -x "$DEST/azci"
  check "the temporary file is gone" test ! -e "$DEST/.azci.new"
  run_case "the installed program runs" 0 "the fake program" "$DEST/azci"
  run_case "installs again over the first (an update)" 0 "Installed azci" env AZLIN_INSTALL_DIR="$DEST" bash "$SRC/install.sh"
  check "the temporary folder of the script is gone" bash -c 'ls "${TMPDIR:-/tmp}"/azlin-install.* > /dev/null 2>&1 && exit 1 || exit 0'

  next_dest
  run_case "piped into bash, as curl | bash" 0 "Installed azci" env AZLIN_INSTALL_SOURCE="$SRC" AZLIN_INSTALL_DIR="$DEST" bash -c 'bash < "$1"' proof "$SRC/install.sh"
  next_dest
  run_case "a source with file://" 0 "Installed azci" env AZLIN_INSTALL_SOURCE="file://$SRC" AZLIN_INSTALL_DIR="$DEST" bash "$SRC/install.sh"
  next_dest
  sed 's|__PROGRAM__|azproxy|g' "$WORK/install-noprogram.sh" > "$WORK/install-azproxy.sh"
  run_case "the server fills the program (azproxy)" 0 "Installed azproxy 0.0.0-proof" env AZLIN_INSTALL_SOURCE="$SRC" AZLIN_INSTALL_DIR="$DEST" bash "$WORK/install-azproxy.sh"
  check "the last line of azproxy" last_line_is "Next: azproxy --help"
  check "azproxy is in place" test -x "$DEST/azproxy"
  next_dest
  run_case "AZLIN_INSTALL_PROGRAM names the program of a filled template" 0 "Installed azproxy" env AZLIN_INSTALL_PROGRAM=azproxy AZLIN_INSTALL_SOURCE="$SRC" AZLIN_INSTALL_DIR="$DEST" bash "$WORK/install-noprogram.sh"

  section "install.sh refuses"
  next_dest
  run_case "a template that the server has not filled" 2 "template" env AZLIN_INSTALL_SOURCE="$SRC" AZLIN_INSTALL_DIR="$DEST" bash "$WORK/install-noprogram.sh"
  run_case "the raw template of the repository" 2 "template" bash "$HERE/install.sh"
  run_case "sh instead of bash" 2 "needs bash" sh "$SRC/install.sh"
  run_case "a system that is not supported" 2 "unsupported system" env AZLIN_INSTALL_PLATFORM=riscv64-linux AZLIN_INSTALL_SOURCE="$SRC" bash "$SRC/install.sh"
  run_case "a system without a check tool in the script" 2 "no signed install" env AZLIN_INSTALL_PLATFORM=aarch64-macos AZLIN_INSTALL_SOURCE="$SRC" bash "$SRC/install.sh"
  run_case "a system that the manifest has no build for" 2 "no build of azci for $OTHER_PLATFORM" env AZLIN_INSTALL_PLATFORM="$OTHER_PLATFORM" AZLIN_INSTALL_SOURCE="$SRC" bash "$SRC/install.sh"
  run_case "a source over http" 2 "https address or a folder" env AZLIN_INSTALL_SOURCE="http://127.0.0.1:1" bash "$SRC/install.sh"
  run_case "a source with a relative folder" 2 "https address or a folder" env AZLIN_INSTALL_SOURCE="source" bash "$SRC/install.sh"
  run_case "a source without the files" 3 "not in the local source" env AZLIN_INSTALL_SOURCE="$WORK/empty" bash "$SRC/install.sh"
  run_case "an https source that does not answer" 3 "download failed" env AZLIN_INSTALL_SOURCE="https://127.0.0.1:9" bash "$SRC/install.sh"
  run_case "a folder that cannot be made" 5 "cannot make the folder" env AZLIN_INSTALL_DIR="$WORK/afile/sub" bash "$SRC/install.sh"

  section "install.sh checks what it downloads (nothing is installed after a refusal)"
  variant prog
  flip_first_byte "$WORK/v-prog/azci/$PROGFILE"
  next_dest
  run_case "a changed program (same size)" 4 "sha256" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-prog/install.sh"
  check "nothing installed after a changed program" nothing_installed
  variant size
  printf 'X' >> "$WORK/v-size/azci/$PROGFILE"
  next_dest
  run_case "a program of another size" 4 "bytes" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-size/install.sh"
  check "nothing installed after another size" nothing_installed
  variant manifest
  sed 's/^version .*/version 9.9.9/' "$SRC/azci/manifest" > "$WORK/v-manifest/azci/manifest.new"
  mv "$WORK/v-manifest/azci/manifest.new" "$WORK/v-manifest/azci/manifest"
  next_dest
  run_case "a changed manifest" 4 "signature of the manifest is not good" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-manifest/install.sh"
  check "nothing installed after a changed manifest" nothing_installed
  variant sig
  head -c 100 "$SRC/azci/manifest.sig" > "$WORK/v-sig/azci/sig.part"
  mv "$WORK/v-sig/azci/sig.part" "$WORK/v-sig/azci/manifest.sig"
  next_dest
  run_case "a short signature" 4 "signature of the manifest is not good" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-sig/install.sh"
  variant helper
  cp "$SIGN" "$WORK/v-helper/azlin-verify-$PLATFORM"
  next_dest
  run_case "a changed check tool" 4 "azlin-verify-$PLATFORM has the sha256" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-helper/install.sh"
  check "nothing installed after a changed check tool" nothing_installed
  next_dest
  run_case "a script with another key" 4 "signature of the manifest is not good" env AZLIN_INSTALL_SOURCE="$SRC" AZLIN_INSTALL_DIR="$DEST" bash "$WORK/install-otherkey.sh"
  check "nothing installed after another key" nothing_installed
  variant other
  cp "$SRC/azproxy/manifest" "$WORK/v-other/azci/manifest"
  cp "$SRC/azproxy/manifest.sig" "$WORK/v-other/azci/manifest.sig"
  next_dest
  run_case "a signed manifest of another program" 4 "not for 'azci'" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-other/install.sh"
  check "nothing installed after another program's manifest" nothing_installed
  mkdir -p "$WORK/v-missing/azci"
  cp "$SRC/install.sh" "$WORK/v-missing/install.sh"
  cp "$SRC/azci/manifest" "$SRC/azci/manifest.sig" "$WORK/v-missing/azci/"
  cp "$SRC/azlin-verify-$PLATFORM" "$WORK/v-missing/"
  next_dest
  run_case "a program file that is not there" 3 "not in the local source" env AZLIN_INSTALL_DIR="$DEST" bash "$WORK/v-missing/install.sh"
  check "nothing installed after a missing file" nothing_installed

  section "install.sh and the serial of the manifest"
  prove_serial sh
else
  section "install.sh on Windows"
  run_case "install.sh sends Windows to install.ps1" 2 "install.ps1" env AZLIN_INSTALL_SOURCE="$SRC" bash "$SRC/install.sh"
fi

# ---- 5. install.ps1 ----
section "install.ps1 ($PWSH)"
if [ -z "$PWSH" ]; then
  skip "install.ps1 not run: no PowerShell on this runner"
else
  PROGEXE="azci$EXE"
  PROGFILE="azci-$PLATFORM$EXE"
  psrun() { # psrun NAME WANT TEXT SCRIPT [ENV=VALUE]...: the script by the PowerShell of this runner
    local name="$1" want="$2" text="$3" script="$4"
    shift 4
    run_case "$name" "$want" "$text" env "$PS_PLATENV" "$@" "${PS_RUN[@]}" "$(native "$script")"
  }
  ps_nothing_installed() { [ ! -e "$DEST/$PROGEXE" ] && [ ! -e "$DEST/.azci.new" ]; }
  next_dest
  psrun "installs from the folder next to the script" 0 "Installed azci 0.0.0-proof" "$SRC/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  check "the last line is the next command" last_line_is "Next: azci --help"
  check "the installed program is the one of the manifest" cmp -s "$WORK/fake-program" "$DEST/$PROGEXE"
  run_case "the installed program runs" 0 "the fake program" "$DEST/$PROGEXE"
  psrun "installs again over the first (an update)" 0 "Installed azci" "$SRC/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  check "the temporary file is gone" test ! -e "$DEST/.azci.new"
  next_dest
  psrun "AZLIN_INSTALL_SOURCE with the filled-in program of the server" 0 "Installed azproxy" "$WORK/install-noprogram.ps1" AZLIN_INSTALL_PROGRAM=azproxy AZLIN_INSTALL_SOURCE="$(native "$SRC")" AZLIN_INSTALL_DIR="$(native "$DEST")"

  next_dest
  psrun "a template that the server has not filled" 2 "template" "$WORK/install-noprogram.ps1" AZLIN_INSTALL_SOURCE="$(native "$SRC")" AZLIN_INSTALL_DIR="$(native "$DEST")"
  psrun "the raw template of the repository" 2 "template" "$HERE/install.ps1"
  psrun "a system that is not supported" 2 "unsupported system" "$SRC/install.ps1" AZLIN_INSTALL_PLATFORM=riscv64-linux AZLIN_INSTALL_SOURCE="$(native "$SRC")"
  psrun "a system that the manifest has no build for" 2 "no build of azci for $OTHER_PLATFORM" "$SRC/install.ps1" AZLIN_INSTALL_PLATFORM="$OTHER_PLATFORM" AZLIN_INSTALL_SOURCE="$(native "$SRC")"
  psrun "a source over http" 2 "https address or a folder" "$SRC/install.ps1" AZLIN_INSTALL_SOURCE="http://127.0.0.1:1"
  psrun "a source without the files" 3 "not in the local source" "$SRC/install.ps1" AZLIN_INSTALL_SOURCE="$(native "$WORK/empty")"
  psrun "an https source that does not answer" 3 "download failed" "$SRC/install.ps1" AZLIN_INSTALL_SOURCE="https://127.0.0.1:9"
  psrun "a folder that cannot be made" 5 "cannot put the program in place" "$SRC/install.ps1" AZLIN_INSTALL_DIR="$(native "$WORK/afile")/sub"

  variant psprog
  flip_first_byte "$WORK/v-psprog/azci/$PROGFILE"
  next_dest
  psrun "a changed program (same size)" 4 "sha256" "$WORK/v-psprog/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  check "nothing installed after a changed program" ps_nothing_installed
  variant pssize
  printf 'X' >> "$WORK/v-pssize/azci/$PROGFILE"
  next_dest
  psrun "a program of another size" 4 "bytes" "$WORK/v-pssize/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  variant psmanifest
  sed 's/^version .*/version 9.9.9/' "$SRC/azci/manifest" > "$WORK/v-psmanifest/azci/manifest.new"
  mv "$WORK/v-psmanifest/azci/manifest.new" "$WORK/v-psmanifest/azci/manifest"
  next_dest
  psrun "a changed manifest" 4 "signature of the manifest is not good" "$WORK/v-psmanifest/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  check "nothing installed after a changed manifest" ps_nothing_installed
  variant pshelper
  cp "$SIGN" "$WORK/v-pshelper/azlin-verify-$PLATFORM$EXE"
  next_dest
  psrun "a changed check tool" 4 "has the sha256" "$WORK/v-pshelper/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"
  check "nothing installed after a changed check tool" ps_nothing_installed
  next_dest
  psrun "a script with another key" 4 "signature of the manifest is not good" "$WORK/install-otherkey.ps1" AZLIN_INSTALL_SOURCE="$(native "$SRC")" AZLIN_INSTALL_DIR="$(native "$DEST")"
  variant psother
  cp "$SRC/azproxy/manifest" "$WORK/v-psother/azci/manifest"
  cp "$SRC/azproxy/manifest.sig" "$WORK/v-psother/azci/manifest.sig"
  next_dest
  psrun "a signed manifest of another program" 4 "not for 'azci'" "$WORK/v-psother/install.ps1" AZLIN_INSTALL_DIR="$(native "$DEST")"

  # irm | iex: the script runs inside the caller's session, must set $LASTEXITCODE and must not end the session.
  IEX_CMD='$s = $env:AZLIN_PROOF_SCRIPT; Get-Content -Raw -LiteralPath $s | Invoke-Expression; Write-Host ("session still open, code " + $LASTEXITCODE); exit $LASTEXITCODE'
  next_dest
  run_case "iex: a good install leaves the session open" 0 "session still open" \
    env "$PS_PLATENV" AZLIN_PROOF_SCRIPT="$(native "$SRC/install.ps1")" AZLIN_INSTALL_SOURCE="$(native "$SRC")" AZLIN_INSTALL_DIR="$(native "$DEST")" "$PWSH" -NoProfile -NonInteractive -Command "$IEX_CMD"
  next_dest
  run_case "iex: a refusal leaves the session open and sets the code" 4 "session still open, code 4" \
    env "$PS_PLATENV" AZLIN_PROOF_SCRIPT="$(native "$WORK/v-psprog/install.ps1")" AZLIN_INSTALL_SOURCE="$(native "$WORK/v-psprog")" AZLIN_INSTALL_DIR="$(native "$DEST")" "$PWSH" -NoProfile -NonInteractive -Command "$IEX_CMD"

  section "install.ps1 and the serial of the manifest ($PWSH)"
  prove_serial ps
fi

# ---- 6. the second source: HTTPS ----
section "install.sh and install.ps1 from a local HTTPS server (the second source, with a test certificate)"
if [ "$OS" != linux ]; then
  skip "https source not run on Windows (the server is a python3 script)"
elif ! command -v python3 > /dev/null 2>&1 || ! command -v openssl > /dev/null 2>&1; then
  skip "https source not run: python3 or openssl is missing"
else
  cat > "$WORK/serve.py" << 'PY'
import functools, http.server, ssl, sys
directory, certfile, keyfile, portfile = sys.argv[1:5]
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=directory)
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.minimum_version = ssl.TLSVersion.TLSv1_2
context.load_cert_chain(certfile, keyfile)
server.socket = context.wrap_socket(server.socket, server_side=True)
with open(portfile, "w") as f:
    f.write(str(server.server_address[1]))
server.serve_forever()
PY
  if openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$WORK/tls.key" -out "$WORK/tls.crt" -days 1 \
    -subj /CN=localhost -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" > "$WORK/tls.log" 2>&1; then
    python3 -I "$WORK/serve.py" "$SRC" "$WORK/tls.crt" "$WORK/tls.key" "$WORK/tls.port" > "$WORK/serve.log" 2>&1 &
    SERVER_PID=$!
    for _ in $(seq 1 40); do
      [ -s "$WORK/tls.port" ] && break
      sleep 0.5
    done
    if [ -s "$WORK/tls.port" ]; then
      URL="https://127.0.0.1:$(cat "$WORK/tls.port")"
      note "local server: $URL (a test certificate; $SRC)"
      next_dest
      run_case "install.sh from https" 0 "Installed azci" env AZLIN_INSTALL_SOURCE="$URL" AZLIN_INSTALL_DIR="$DEST" CURL_CA_BUNDLE="$WORK/tls.crt" SSL_CERT_FILE="$WORK/tls.crt" bash "$SRC/install.sh"
      check "the program from https is the one of the manifest" cmp -s "$WORK/fake-program" "$DEST/azci"
      next_dest
      run_case "install.sh from https refuses a certificate it does not know" 3 "download failed" env AZLIN_INSTALL_SOURCE="$URL" AZLIN_INSTALL_DIR="$DEST" bash "$SRC/install.sh"
      check "nothing installed after an unknown certificate" nothing_installed
      if [ -n "$PWSH" ]; then
        next_dest
        psrun "install.ps1 from https" 0 "Installed azci" "$SRC/install.ps1" AZLIN_INSTALL_SOURCE="$URL" AZLIN_INSTALL_DIR="$DEST" SSL_CERT_FILE="$WORK/tls.crt"
        next_dest
        psrun "install.ps1 from https refuses a certificate it does not know" 3 "download failed" "$SRC/install.ps1" AZLIN_INSTALL_SOURCE="$URL" AZLIN_INSTALL_DIR="$DEST"
      fi
    else
      bad "the local https server did not start"
      show "$WORK/serve.log"
    fi
  else
    bad "openssl could not make a test certificate"
    show "$WORK/tls.log"
  fi
fi

# ---- the end ----
section "secrets"
if grep -rqF "$(od -An -tx1 -N32 "$WORK/test.secret" | tr -d ' \n')" "$WORK"/out.* "$WORK"/*.log 2> /dev/null; then bad "a log or an output file holds the start of the secret key"; else ok "no log and no output holds the start of the secret key"; fi

echo
echo "checks: $PASS ok, $FAIL failed, $SKIP skipped (not run)"
if [ "$FAIL" = 0 ]; then
  echo "RESULT | install proof | pass"
  exit 0
fi
echo "RESULT | install proof | FAIL ($FAIL)"
exit 1
