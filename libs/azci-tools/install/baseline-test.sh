#!/usr/bin/env bash
# baseline-test.sh: the proof that the install scripts take the file of the processor level that the processor runs.
#
#   bash libs/azci-tools/install/baseline-test.sh
#
# It runs on Linux and macOS with bash, node and (for install.ps1) pwsh, when there is one. It makes everything itself and
# needs no network and no key of the release:
#   - the manifests come from make-manifest.sh, signed by a stand-in signer that writes a fixed text as the signature;
#   - the check tool azlin-verify is a stand-in that accepts every signature (the real signature check is part of
#     install-proof.sh, which runs on a GitHub runner);
#   - the programs are small scripts: one prints its level, one stops on an illegal instruction (a signal, as a file built for a
#     better processor does).
# The processors are the files of cpuinfo/: the flags of /proc/cpuinfo of a real machine (fx-8320.txt, the AMD FX-8320 of the
# owner's Linux box) and the flags of processor models. install.sh reads them through AZLIN_INSTALL_CPUINFO, an Intel Mac through
# a stand-in sysctl at the front of the PATH, and install.ps1 through AZLIN_INSTALL_CPUFEATURES.
#
# The folder of the run is made under TMPDIR and stays, so that the output of each case can be read.
# Last line: RESULT | baseline test | pass, or FAIL with the number of failed checks.
set -uo pipefail
export LC_ALL=C

HERE="$(cd "$(dirname "$0")" && pwd)"
CPU="$HERE/cpuinfo"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/azlin-baseline-test.XXXXXX")" || exit 2
PASS=0
FAIL=0
CASES=0
LAST_OUT=""

ok() { PASS=$((PASS + 1)); printf 'ok    %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf 'FAIL  %s\n' "$*"; }
section() { printf '\n== %s\n' "$*"; }
show() { sed 's/^/        | /' "$1" | head -n 30; }
check() {
  local name="$1"
  shift
  if "$@" > /dev/null 2>&1; then ok "$name"; else bad "$name"; fi
}

# run_case NAME WANT_CODE WANT_TEXT COMMAND...: the command must exit with WANT_CODE and its output must hold WANT_TEXT ("-" for
# none). The output is kept in LAST_OUT and shown when SHOW is 1.
SHOW=0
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
  if [ "$SHOW" = 1 ]; then grep -E '^\[4/5\]|^azlin install: (azci for|this )' "$LAST_OUT" | sed 's/^/        | /'; fi
  return 0
}
sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
has_line() { grep -qxF -- "$1" "$LAST_OUT"; }

# ---- the stand-ins ----
mkdir -p "$WORK/bin" "$WORK/tmp" "$WORK/files"
cat > "$WORK/files/azlin-verify" << 'EOF'
#!/bin/sh
echo "verified (stand-in)"
EOF
cat > "$WORK/files/azlin_sign" << 'EOF'
#!/bin/sh
printf 'stand-in signature\n' > "$4"
EOF
chmod 755 "$WORK/files/azlin-verify" "$WORK/files/azlin_sign"
printf 'stand-in secret\n' > "$WORK/files/secret"
# A program that says its level, and one that stops on an illegal instruction, as a file for a better processor does.
write_program() { # write_program FILE LEVEL|illegal
  if [ "$2" = illegal ]; then
    printf '#!/bin/sh\nkill -ILL $$\n' > "$1"
  else
    printf '#!/bin/sh\necho "azci 0.0.0-test %s"\n' "$2" > "$1"
  fi
  chmod 755 "$1"
}
# A key file of the right size (5,248 hex digits). It is a stand-in too: the verify tool does not read it.
head -c 2624 /dev/urandom | od -An -tx1 | tr -d ' \n' > "$WORK/files/key.txt"

# ---- the scripts ----
section "fill.sh writes the baselines of artifact.rs into the scripts"
PLATFORMS_FOR_SCRIPT=()
for platform in x86_64-linux aarch64-linux x86_64-macos aarch64-macos x86_64-windows aarch64-windows; do
  PLATFORMS_FOR_SCRIPT+=("$platform=$WORK/files/azlin-verify")
done
for template in install.sh install.ps1; do
  bash "$HERE/fill.sh" "$HERE/$template" "$WORK/$template" azci "$WORK/files/key.txt" https://example.invalid/install "${PLATFORMS_FOR_SCRIPT[@]}" > "$WORK/fill.log" 2>&1 \
    && ok "fill.sh $template" || { bad "fill.sh $template"; show "$WORK/fill.log"; }
done
check "install.sh has no placeholder left" bash -c "! grep -q '__BASELINES__' '$WORK/install.sh'"
check "install.ps1 has no placeholder left" bash -c "! grep -q '__BASELINES__' '$WORK/install.ps1'"
check "install.sh is valid bash" bash -n "$WORK/install.sh"
node "$HERE/../worker/make-baselines.mjs" sh > "$WORK/part.sh" 2> /dev/null
check "install.sh holds the table that make-baselines.mjs writes" bash -c "grep -qxF -- \"\$(grep '^BASELINES=' '$WORK/part.sh')\" '$WORK/install.sh'"
for level in x86-64-v2 x86-64-v3 x86-64-v4; do
  check "the table of the scripts names $level" grep -q "$level" "$WORK/install.sh"
done

# ---- manifests ----
# manifest NAME PLATFORM[@LEVEL=KIND]...: a source folder with the manifest of azci for the files made by write_program.
# KIND is the level a good file says, or illegal.
manifest() {
  local dir="$WORK/src-$1" args=() entry spec kind file n=0
  shift
  mkdir -p "$dir/azci"
  for entry in "$@"; do
    spec="${entry%%=*}"
    kind="${entry#*=}"
    n=$((n + 1))
    file="$WORK/files/prog-$n-$$"
    write_program "$file" "$kind"
    args+=("$spec=$file")
  done
  cp "$WORK/files/azlin-verify" "$dir/azlin-verify-x86_64-linux"
  for p in aarch64-linux x86_64-macos aarch64-macos; do cp "$WORK/files/azlin-verify" "$dir/azlin-verify-$p"; done
  AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$dir" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" "${args[@]}" > "$WORK/make.log" 2>&1 \
    || { bad "make-manifest.sh for $dir"; show "$WORK/make.log"; return 1; }
  printf '%s' "$dir"
}
# install SRC PLATFORM CPUINFO [ENV=VALUE...]: runs install.sh into a new folder DEST.
DESTS=0
install_sh() {
  local src="$1" platform="$2" cpuinfo="$3"
  shift 3
  DESTS=$((DESTS + 1))
  DEST="$WORK/dest.$DESTS"
  env AZLIN_INSTALL_SOURCE="$src" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM="$platform" AZLIN_INSTALL_CPUINFO="$cpuinfo" TMPDIR="$WORK/tmp" "$@" bash "$WORK/install.sh"
}
level_of_installed() { "$DEST/azci" --version 2> /dev/null; }

section "format 2: one file for each level; the script takes the best level that the processor runs"
FULL="$(manifest full x86_64-linux@x86-64-v2=x86-64-v2 x86_64-linux@x86-64-v3=x86-64-v3 x86_64-linux@x86-64-v4=x86-64-v4 aarch64-linux=aarch64)"
head -n 8 "$FULL/azci/manifest" | sed 's/^/        | /'
check "the manifest is format 2" bash -c "[ \"\$(sed -n 1p '$FULL/azci/manifest')\" = 'azlin-install-manifest 2' ]"
check "the x86_64 file lines end with the level" bash -c "grep -E '^file x86_64-linux azci-x86_64-linux-(x86-64-v[234]) [0-9a-f]{64} [0-9]+ x86-64-v[234]\$' '$FULL/azci/manifest' | wc -l | grep -q 3"
check "the arm64 file line has no level" bash -c "grep -qE '^file aarch64-linux azci-aarch64-linux [0-9a-f]{64} [0-9]+\$' '$FULL/azci/manifest'"
SHOW=1
for pair in "skylake-avx512:x86-64-v4" "haswell:x86-64-v3" "westmere:x86-64-v2" "sandy-bridge:x86-64-v2" "fx-8320:x86-64-v2" "haswell-no-movbe:x86-64-v2"; do
  cpu="${pair%%:*}"
  level="${pair#*:}"
  run_case "$cpu takes $level" 0 "($level) and checking its sha256" install_sh "$FULL" x86_64-linux "$CPU/$cpu.txt"
  [ "$(level_of_installed)" = "azci 0.0.0-test $level" ] && ok "  the installed file says $level" || bad "  the installed file says $(level_of_installed)"
done
SHOW=0

section "a processor below the floor, and a system that does not tell"
SHOW=1
run_case "core2 (no SSE4.1, SSE4.2, POPCNT) runs no build" 2 "the processor lacks sse4_1 sse4_2 popcnt" install_sh "$FULL" x86_64-linux "$CPU/core2.txt"
check "  no file was installed" test ! -e "$DEST/azci"
run_case "no cpuinfo: the lowest level is tried first" 0 "so x86-64-v2 is tried first" install_sh "$FULL" x86_64-linux "$WORK/no-such-file"
[ "$(level_of_installed)" = "azci 0.0.0-test x86-64-v2" ] && ok "  the installed file says x86-64-v2" || bad "  the installed file says $(level_of_installed)"
SHOW=0

section "a file that stops on an illegal instruction: the next lower level is taken"
SHOW=1
ILL1="$(manifest ill1 x86_64-linux@x86-64-v2=x86-64-v2 x86_64-linux@x86-64-v3=x86-64-v3 x86_64-linux@x86-64-v4=illegal)"
run_case "v4 stops, v3 runs" 0 "azci for x86-64-v4 stopped on an illegal instruction; taking x86-64-v3" install_sh "$ILL1" x86_64-linux "$CPU/skylake-avx512.txt"
[ "$(level_of_installed)" = "azci 0.0.0-test x86-64-v3" ] && ok "  the installed file says x86-64-v3" || bad "  the installed file says $(level_of_installed)"
ILL2="$(manifest ill2 x86_64-linux@x86-64-v2=x86-64-v2 x86_64-linux@x86-64-v3=illegal x86_64-linux@x86-64-v4=illegal)"
run_case "v4 and v3 stop, v2 runs" 0 "azci for x86-64-v3 stopped on an illegal instruction; taking x86-64-v2" install_sh "$ILL2" x86_64-linux "$CPU/skylake-avx512.txt"
has_line "azlin install: azci for x86-64-v4 stopped on an illegal instruction; taking x86-64-v3" && ok "  the first line says v4 then v3" || bad "  the line for v4 is missing"
[ "$(level_of_installed)" = "azci 0.0.0-test x86-64-v2" ] && ok "  the installed file says x86-64-v2" || bad "  the installed file says $(level_of_installed)"
ILL3="$(manifest ill3 x86_64-linux@x86-64-v2=illegal x86_64-linux@x86-64-v3=illegal)"
run_case "every level stops" 2 "this processor runs no build of azci: x86-64-v2 stopped on an illegal instruction" install_sh "$ILL3" x86_64-linux "$CPU/haswell.txt"
check "  no file was installed" test ! -e "$DEST/azci"
SHOW=0
ONLY2="$(manifest only2 x86_64-linux@x86-64-v2=x86-64-v2)"
run_case "a manifest with the level v2 only, a processor of v3" 0 "(x86-64-v2) and checking" install_sh "$ONLY2" x86_64-linux "$CPU/haswell.txt"

section "a manifest of format 1 and a platform without levels: one file, which runs once before it is installed"
OLD="$WORK/src-old"
mkdir -p "$OLD"
cp "$WORK/files/azlin-verify" "$OLD/azlin-verify-x86_64-linux"
write_program "$WORK/files/old-good" "of format 1"
write_program "$WORK/files/old-illegal" illegal
AZLIN_MANIFEST_FORMAT=1 AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$OLD" azci 0.0.9 1 "azci --help" "$WORK/files/secret" "x86_64-linux=$WORK/files/old-good" > "$WORK/make.log" 2>&1 \
  || { bad "make-manifest.sh format 1"; show "$WORK/make.log"; }
check "the manifest is format 1, a file line of five words" bash -c "[ \"\$(sed -n 1p '$OLD/azci/manifest')\" = 'azlin-install-manifest 1' ] && grep -qE '^file x86_64-linux azci-x86_64-linux [0-9a-f]{64} [0-9]+\$' '$OLD/azci/manifest'"
run_case "make-manifest.sh of format 1 refuses a level" 2 "has no processor levels" env AZLIN_MANIFEST_FORMAT=1 AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/mm4" azci 0.0.9 1 "x" "$WORK/files/secret" "x86_64-linux@x86-64-v2=$WORK/files/old-illegal"
SHOW=1
run_case "format 1 manifest, an x86_64 line without a level" 0 "Installed azci 0.0.9" install_sh "$OLD" x86_64-linux "$CPU/haswell.txt"
SHOW=0
check "  the installed file is the one of the manifest" cmp -s "$WORK/files/old-good" "$DEST/azci"
check "  the serial file holds 1" bash -c "[ \"\$(cat '$DEST/.azci.serial')\" = 1 ]"
OLD2="$WORK/src-old2"
mkdir -p "$OLD2"
cp -R "$OLD/azci" "$OLD2/azci"
cp "$OLD/azlin-verify-x86_64-linux" "$OLD2/"
sed -i.bak '1s/ 1$/ 3/' "$OLD2/azci/manifest" && rm -f "$OLD2/azci/manifest.bak"
run_case "a manifest of format 3 is refused" 4 "the manifest has an unknown format" install_sh "$OLD2" x86_64-linux "$CPU/haswell.txt"
OLD3="$WORK/src-old3"
mkdir -p "$OLD3"
cp -R "$OLD/azci" "$OLD3/azci"
cp "$OLD/azlin-verify-x86_64-linux" "$OLD3/"
sed -i.bak 's/^\(file x86_64-linux .*\)$/\1 x86-64-v2/' "$OLD3/azci/manifest" && rm -f "$OLD3/azci/manifest.bak"
run_case "a level in a manifest of format 1 is refused" 4 "but its format is 1" install_sh "$OLD3" x86_64-linux "$CPU/haswell.txt"
OLD4="$WORK/src-old4"
mkdir -p "$OLD4"
cp -R "$OLD/azci" "$OLD4/azci"
cp "$OLD/azlin-verify-x86_64-linux" "$OLD4/"
sed -i.bak '1s/ 1$/ 2/' "$OLD4/azci/manifest" && rm -f "$OLD4/azci/manifest.bak"
run_case "an x86_64 file line without a level in a manifest of format 2 is refused" 4 "without a processor level" install_sh "$OLD4" x86_64-linux "$CPU/haswell.txt"
ARM="$(manifest arm aarch64-linux=illegal)"
run_case "format 2, arm64: the one file stops on an illegal instruction and is not installed" 2 "this processor runs no build of azci: aarch64-linux stopped on an illegal instruction" install_sh "$ARM" aarch64-linux "$CPU/arm64.txt"
check "  no file was installed" test ! -e "$DEST/azci"
check "  bash adds no message of its own" bash -c "! grep -q 'line [0-9]' '$LAST_OUT'"
MIX="$WORK/src-mix"
mkdir -p "$MIX"
cp -R "$FULL/azci" "$MIX/azci"
cp "$FULL/azlin-verify-x86_64-linux" "$MIX/"
sed -i.bak 's/^\(file x86_64-linux azci-x86_64-linux-x86-64-v4 .*\) x86-64-v4$/\1/' "$MIX/azci/manifest" && rm -f "$MIX/azci/manifest.bak"
run_case "file lines of one platform with and without a level are refused" 4 "with and without a processor level" install_sh "$MIX" x86_64-linux "$CPU/haswell.txt"

section "an Intel Mac asks sysctl"
cat > "$WORK/bin/sysctl" << 'EOF'
#!/bin/sh
cat "${AZLIN_TEST_SYSCTL}"
EOF
chmod 755 "$WORK/bin/sysctl"
MAC="$(manifest mac x86_64-macos@x86-64-v2=x86-64-v2 x86_64-macos@x86-64-v3=x86-64-v3 x86_64-macos@x86-64-v4=x86-64-v4)"
SHOW=1
run_case "an Intel Mac of Haswell takes x86-64-v3" 0 "(x86-64-v3) and checking its sha256" install_sh "$MAC" x86_64-macos /nonexistent PATH="$WORK/bin:$PATH" AZLIN_TEST_SYSCTL="$CPU/mac-haswell-sysctl.txt"
[ "$(level_of_installed)" = "azci 0.0.0-test x86-64-v3" ] && ok "  the installed file says x86-64-v3" || bad "  the installed file says $(level_of_installed)"
run_case "an Intel Mac of Core 2 runs no build" 2 "the processor lacks sse4_2 popcnt" install_sh "$MAC" x86_64-macos /nonexistent PATH="$WORK/bin:$PATH" AZLIN_TEST_SYSCTL="$CPU/mac-core2-sysctl.txt"
SHOW=0

section "make-manifest.sh"
run_case "an x86_64 platform needs a level" 2 "needs a processor level" env AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/mm1" azci 0.0.0 1 "x" "$WORK/files/secret" "x86_64-linux=$WORK/files/prog-1-$$"
run_case "an arm64 platform takes no level" 2 "takes no processor level" env AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/mm2" azci 0.0.0 1 "x" "$WORK/files/secret" "aarch64-linux@x86-64-v2=$WORK/files/prog-1-$$"
run_case "a level twice is refused" 2 "is there twice" env AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/mm3" azci 0.0.0 1 "x" "$WORK/files/secret" "x86_64-linux@x86-64-v2=$WORK/files/prog-1-$$" "x86_64-linux@x86-64-v2=$WORK/files/prog-1-$$"

section "the age of the manifest: a fresh install refuses an old signed manifest"
NOW_S="$(date +%s)"
DAY=86400
aged() { # aged NAME SECONDS_AGO: a source whose manifest was issued that many seconds before now (negative: after now)
  local dir="$WORK/src-$1" file="$WORK/files/prog-aged-$1"
  mkdir -p "$dir/azci"
  write_program "$file" aarch64
  cp "$WORK/files/azlin-verify" "$dir/azlin-verify-aarch64-linux"
  AZLIN_MANIFEST_ISSUED="$((NOW_S - $2))" AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$dir" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" "aarch64-linux=$file" > "$WORK/make.log" 2>&1 \
    || { bad "make-manifest.sh for the aged source $1"; show "$WORK/make.log"; }
  printf '%s' "$dir"
}
AGE_FRESH="$(aged fresh 3600)"
check "the manifest has an issued line of ten digits" grep -qE '^issued [0-9]{10}$' "$AGE_FRESH/azci/manifest"
run_case "a manifest issued an hour ago installs" 0 "Installed azci" install_sh "$AGE_FRESH" aarch64-linux "$CPU/arm64.txt"
check "  the key id is printed at the start and again before the next command" bash -c "[ \"\$(grep -c 'key id' '$LAST_OUT')\" = 2 ] && [ \"\$(tail -n 2 '$LAST_OUT' | head -n 1 | grep -c 'key id')\" = 1 ]"
AGE_399="$(aged d399 $((399 * DAY)))"
run_case "a manifest issued 399 days ago installs" 0 "Installed azci" install_sh "$AGE_399" aarch64-linux "$CPU/arm64.txt"
AGE_401="$(aged d401 $((401 * DAY)))"
run_case "a manifest issued 401 days ago is refused" 4 "issued 401 days ago, over the limit of 400 days" install_sh "$AGE_401" aarch64-linux "$CPU/arm64.txt"
check "  no program was installed" test ! -e "$DEST/azci"
AGE_2Y="$(aged y2 $((730 * DAY)))"
run_case "a manifest issued two years ago is refused by a fresh install" 4 "issued 730 days ago" install_sh "$AGE_2Y" aarch64-linux "$CPU/arm64.txt"
check "  no program and no serial file were installed" bash -c "[ ! -e '$DEST/azci' ] && [ ! -e '$DEST/.azci.serial' ]"
run_case "AZLIN_INSTALL_MAX_AGE_DAYS=800 accepts the manifest of two years" 0 "Installed azci" install_sh "$AGE_2Y" aarch64-linux "$CPU/arm64.txt" AZLIN_INSTALL_MAX_AGE_DAYS=800
AGE_11="$(aged d11 $((11 * DAY)))"
run_case "AZLIN_INSTALL_MAX_AGE_DAYS=10 refuses a manifest of 11 days" 4 "over the limit of 10 days" install_sh "$AGE_11" aarch64-linux "$CPU/arm64.txt" AZLIN_INSTALL_MAX_AGE_DAYS=10
for bad_days in abc 0 123456 "1 2"; do
  run_case "AZLIN_INSTALL_MAX_AGE_DAYS='$bad_days' is refused" 2 "AZLIN_INSTALL_MAX_AGE_DAYS is" install_sh "$AGE_FRESH" aarch64-linux "$CPU/arm64.txt" AZLIN_INSTALL_MAX_AGE_DAYS="$bad_days"
done
AGE_SOON="$(aged soon -$((DAY)))"
run_case "a manifest issued one day ahead of this clock installs" 0 "Installed azci" install_sh "$AGE_SOON" aarch64-linux "$CPU/arm64.txt"
AGE_AHEAD="$(aged ahead -$((3 * DAY)))"
run_case "a manifest issued three days ahead of this clock is refused" 4 "issued in the future" install_sh "$AGE_AHEAD" aarch64-linux "$CPU/arm64.txt"
AGE_NONE="$WORK/src-noissued"
mkdir -p "$AGE_NONE"
cp -R "$AGE_FRESH/azci" "$AGE_NONE/azci"
cp "$AGE_FRESH/azlin-verify-aarch64-linux" "$AGE_NONE/"
sed -i.bak '/^issued /d' "$AGE_NONE/azci/manifest" && rm -f "$AGE_NONE/azci/manifest.bak"
run_case "a manifest without an issued line is refused" 4 "has no issued time" install_sh "$AGE_NONE" aarch64-linux "$CPU/arm64.txt"
AGE_BAD="$WORK/src-badissued"
mkdir -p "$AGE_BAD"
cp -R "$AGE_FRESH/azci" "$AGE_BAD/azci"
cp "$AGE_FRESH/azlin-verify-aarch64-linux" "$AGE_BAD/"
sed -i.bak 's/^issued .*/issued 17x/' "$AGE_BAD/azci/manifest" && rm -f "$AGE_BAD/azci/manifest.bak"
run_case "an issued time that is not digits is refused" 4 "an issued time that is not digits" install_sh "$AGE_BAD" aarch64-linux "$CPU/arm64.txt"
sed -i.bak 's/^issued .*/issued 1234567890123/' "$AGE_BAD/azci/manifest" && rm -f "$AGE_BAD/azci/manifest.bak"
run_case "an issued time of 13 digits is refused" 4 "more than 12 digits" install_sh "$AGE_BAD" aarch64-linux "$CPU/arm64.txt"
run_case "make-manifest.sh refuses an issued time that is not digits" 2 "is not seconds since 1970" \
  env AZLIN_MANIFEST_ISSUED=yesterday AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/mm5" azci 0.0.0 1 x "$WORK/files/secret" "aarch64-linux=$WORK/files/old-illegal"

# ---- install.ps1, with pwsh ----
section "install.ps1"
if command -v pwsh > /dev/null 2>&1; then
  # On Linux the script runs for the platform x86_64-windows with the stand-ins; AZLIN_INSTALL_CPUFEATURES replaces the call to Windows.
  WIN="$WORK/src-win"
  mkdir -p "$WIN/azci"
  for pair in "x86-64-v2:x86-64-v2" "x86-64-v3:x86-64-v3" "x86-64-v4:illegal"; do
    level="${pair%%:*}"
    write_program "$WORK/files/win-$level.exe" "${pair#*:}"
  done
  cp "$WORK/files/azlin-verify" "$WIN/azlin-verify-x86_64-windows.exe"
  AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WIN" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" \
    "x86_64-windows@x86-64-v2=$WORK/files/win-x86-64-v2.exe" "x86_64-windows@x86-64-v3=$WORK/files/win-x86-64-v3.exe" "x86_64-windows@x86-64-v4=$WORK/files/win-x86-64-v4.exe" > /dev/null
  # The numbers of IsProcessorFeaturePresent: 10 13 14 17 36 37 38 are v2 and 39 40 are v3, 41 is v4.
  win_run() {
    DESTS=$((DESTS + 1))
    DEST="$WORK/dest.$DESTS"
    env AZLIN_INSTALL_SOURCE="$WIN" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM=x86_64-windows AZLIN_INSTALL_CPUFEATURES="$1" TMPDIR="$WORK/tmp" \
      pwsh -NoProfile -File "$WORK/install.ps1"
  }
  SHOW=1
  run_case "install.ps1: features of v4, the v4 file stops, v3 is taken" 0 "azci for x86-64-v4 stopped on an illegal instruction; taking x86-64-v3" win_run "10,13,14,17,36,37,38,39,40,41"
  run_case "install.ps1: features of v3 take x86-64-v3" 0 "(x86-64-v3) and checking" win_run "10,13,14,17,36,37,38,39,40"
  run_case "install.ps1: features of v2 take x86-64-v2" 0 "(x86-64-v2) and checking" win_run "10,13,14,17,36,37,38"
  run_case "install.ps1: a processor without SSE4.2 runs no build" 2 "the processor lacks sse4_2" win_run "10,13,14,17,36,37"
  run_case "install.ps1: a system that does not tell takes the lowest level first" 0 "so x86-64-v2 is tried first" win_run "unknown"
  SHOW=0
  # The age rule of install.ps1: the same sources as the shell script, for the platform aarch64-windows.
  win_age_run() { # win_age_run SOURCE [ENV=VALUE...]
    local src="$1"
    shift
    DESTS=$((DESTS + 1))
    DEST="$WORK/dest.$DESTS"
    env AZLIN_INSTALL_SOURCE="$src" AZLIN_INSTALL_DIR="$DEST" AZLIN_INSTALL_PLATFORM=aarch64-windows TMPDIR="$WORK/tmp" "$@" pwsh -NoProfile -File "$WORK/install.ps1"
  }
  win_aged() { # win_aged NAME SECONDS_AGO: a source of aarch64-windows with the manifest issued that many seconds before now
    local dir="$WORK/src-win-$1" file="$WORK/files/win-aged-$1.exe"
    mkdir -p "$dir/azci"
    write_program "$file" aarch64
    cp "$WORK/files/azlin-verify" "$dir/azlin-verify-aarch64-windows.exe"
    AZLIN_MANIFEST_ISSUED="$((NOW_S - $2))" AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$dir" azci 0.0.0-test 2 "azci --help" "$WORK/files/secret" "aarch64-windows=$file" > "$WORK/make.log" 2>&1 \
      || { bad "make-manifest.sh for the aged Windows source $1"; show "$WORK/make.log"; }
    printf '%s' "$dir"
  }
  run_case "install.ps1: a manifest issued an hour ago installs" 0 "Installed azci" win_age_run "$(win_aged fresh 3600)"
  run_case "install.ps1: a manifest issued 401 days ago is refused" 4 "issued 401 days ago, over the limit of 400 days" win_age_run "$(win_aged d401 $((401 * DAY)))"
  run_case "install.ps1: AZLIN_INSTALL_MAX_AGE_DAYS=800 accepts a manifest of two years" 0 "Installed azci" win_age_run "$(win_aged y2 $((730 * DAY)))" AZLIN_INSTALL_MAX_AGE_DAYS=800
  run_case "install.ps1: a manifest issued three days ahead is refused" 4 "issued in the future" win_age_run "$(win_aged ahead -$((3 * DAY)))"
  AGE_WNONE="$WORK/src-win-noissued"
  mkdir -p "$AGE_WNONE"
  cp -R "$WORK/src-win-fresh/azci" "$AGE_WNONE/azci"
  cp "$WORK/src-win-fresh/azlin-verify-aarch64-windows.exe" "$AGE_WNONE/"
  sed -i.bak '/^issued /d' "$AGE_WNONE/azci/manifest" && rm -f "$AGE_WNONE/azci/manifest.bak"
  run_case "install.ps1: a manifest without an issued line is refused" 4 "has no issued time" win_age_run "$AGE_WNONE"
else
  printf 'SKIP  install.ps1: pwsh is not on this machine\n'
fi

section "the holes that a release fixes stand in its manifest, one on each line"
HOLED="$WORK/holed"
# the last line has no line end, as an editor may leave it: the "file" line behind it stays a line of its own
printf '# ID WEIGHT FROM BELOW WORDS\n\nAZ-1 high - 0.3.3 A page could read a file.\nAZ-2 low 0.3.0 0.3.3 A log named a visitor.' > "$WORK/files/holes.txt"
AZLIN_MANIFEST_HOLES="$WORK/files/holes.txt" AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$HOLED" azci 0.3.3 3 "azci --help" "$WORK/files/secret" "aarch64-linux=$WORK/files/old-illegal" > "$WORK/make.log" 2>&1 \
  || { bad "make-manifest.sh with holes"; show "$WORK/make.log"; }
check "both holes are there, the comment and the empty line are not" bash -c "[ \"\$(grep -c '^hole ' '$HOLED/azci/manifest')\" = 2 ] && ! grep -q '^hole #\|^hole \$' '$HOLED/azci/manifest'"
check "the last hole ends with its words" grep -qxF "hole AZ-2 low 0.3.0 0.3.3 A log named a visitor." "$HOLED/azci/manifest"
check "the file line stands on its own" grep -qE '^file aarch64-linux azci-aarch64-linux [0-9a-f]{64} [0-9]+$' "$HOLED/azci/manifest"
printf 'AZ-3 terrible - 0.3.3 A weight that is no weight.\n' > "$WORK/files/holes-bad.txt"
run_case "a hole of another form is refused" 2 "not ID WEIGHT FROM BELOW WORDS" env AZLIN_MANIFEST_HOLES="$WORK/files/holes-bad.txt" AZLIN_SIGN="$WORK/files/azlin_sign" bash "$HERE/make-manifest.sh" "$WORK/holed-bad" azci 0.3.3 3 "x" "$WORK/files/secret" "aarch64-linux=$WORK/files/old-illegal"

printf '\n%s passed, %s failed\n' "$PASS" "$FAIL"
printf 'the folder of this run: %s\n' "$WORK"
if [ "$FAIL" = 0 ]; then
  printf 'RESULT | baseline test | pass\n'
else
  printf 'RESULT | baseline test | FAIL %s\n' "$FAIL"
  exit 1
fi
