#!/usr/bin/env bash
# The proof of the feature `lan` on a CI runner: what it costs to build, that the build without it is as it was, the tests, the packages it adds
# to the lock against the cargo-vet file, the static build for a node, the plan of the owner's devices, and the program against the multicast of
# one machine (lan-smoke.sh). Runners only. Every number it prints is measured on the runner that printed it.
#   bash libs/azci/analysis/lan_proof.sh linux|mac|linux-smoke
# linux-smoke: the builds and the smoke only, with no tests and no look at the lock (a quick second run)
# One LANPROOF line for each step; the output is in target/out/lan, the two programs for the owner's devices in target/out/bin.
set -u
MODE=${1:-linux}
LINUX=0
FULL=1
case "$MODE" in linux) LINUX=1 ;; linux-smoke) LINUX=1; FULL=0 ;; esac
OUT=target/out/lan
BIN=target/out/bin
W="${RUNNER_TEMP:-$PWD/target}/azci-lan-proof"
mkdir -p "$OUT" "$BIN" "$W"
now() { date +%s; }
# no step of the proof may hold the run: a step that does not end in its time is killed, and the line says so
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
note() { echo "LANPROOF $*"; }
note "machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, $(rustc --version)"
# the AzCI that runs `node add` in the smoke holds the public half of a test release key made for this run
TEST_KEY="$W/release-key-$$"
bash libs/azci/release-record.sh key "$TEST_KEY" > "$OUT/release-key.txt" 2>&1 || { note "test release key exit $?"; cat "$OUT/release-key.txt"; exit 1; }
export AZCI_TEST_RELEASE_KEY="$TEST_KEY"
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features"

build() { # build <name> <features>
  local s e code
  s=$(now)
  cargo build --profile $PROFILE $COMMON --features "$2" > "$OUT/build-$1.txt" 2>&1
  code=$?
  e=$(now)
  note "build $1 (features $2) exit $code seconds $((e - s)) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/build-$1.txt")"
  return $code
}

build plain metrics-db || exit 1
cp target/$PROFILE/azci "$W/azci-plain"
build lan metrics-db,lan || exit 1
cp target/$PROFILE/azci "$W/azci-lan"
( export AZCI_RELEASE_PUBLIC_KEY="$(cat "$TEST_KEY/release.pub")"; build lan-test metrics-db,lan ) || exit 1
cp target/$PROFILE/azci "$W/azci-lan-test"
note "binary plain $(wc -c < "$W/azci-plain") bytes, with lan $(wc -c < "$W/azci-lan") bytes"

# the packages the feature adds to the build of AzCI, and whether cargo-vet has them
if [ "$LINUX" = 1 ] && [ "$FULL" = 1 ]; then
  cargo tree $COMMON --features metrics-db -e normal --prefix none -f '{p}' 2>/dev/null | sed 's/ (\*)$//' | sort -u > "$OUT/tree-plain.txt"
  cargo tree $COMMON --features metrics-db,lan -e normal --prefix none -f '{p}' 2>/dev/null | sed 's/ (\*)$//' | sort -u > "$OUT/tree-lan.txt"
  comm -13 "$OUT/tree-plain.txt" "$OUT/tree-lan.txt" > "$OUT/tree-new.txt"
  comm -23 "$OUT/tree-plain.txt" "$OUT/tree-lan.txt" > "$OUT/tree-gone.txt"
  note "packages in the build: plain $(wc -l < "$OUT/tree-plain.txt"), with lan $(wc -l < "$OUT/tree-lan.txt"), added $(wc -l < "$OUT/tree-new.txt"), gone $(wc -l < "$OUT/tree-gone.txt")"
  while read -r name version rest; do
    [ -z "$name" ] && continue
    case "$rest" in *"("*) continue ;; esac
    v=${version#v}
    where=NOT-COVERED
    for file in supply-chain/config.toml supply-chain/audits.toml supply-chain/imports.lock; do
      [ -f "$file" ] || continue
      if awk -v n="$name" -v v="$v" '
          /^\[\[exemptions\./ || /^\[\[audits\./ || /^\[\[trusted\./ || /^\[\[audits\]\]/ { cur = $0; inblock = (index($0, "." n "]]") > 0) }
          inblock && /^version = / { if (index($0, "\"" v "\"") > 0) found = 1 }
          inblock && /^delta = / { if (index($0, "-> " v "\"") > 0) found = 1 }
          END { exit found ? 0 : 1 }' "$file"; then
        where="$(basename "$file")"
        break
      fi
    done
    note "package added $name $v: $where"
  done < "$OUT/tree-new.txt"
fi

# the tests: with the feature, and without it (the count must be the one of the tree before)
run_tests() { # run_tests <name> <features>
  local s e code
  s=$(now)
  cargo test --profile $PROFILE $COMMON --features "$2" --no-fail-fast > "$OUT/test-$1.txt" 2>&1
  code=$?
  e=$(now)
  passed=$(grep -h '^test result:' "$OUT/test-$1.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
  note "tests $1 (features $2) exit $code seconds $((e - s)): $passed; warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/test-$1.txt")"
  note "tests $1: lan tests $(grep -c '^test lan::tests::.* ok$' "$OUT/test-$1.txt") ok, $(grep -c '^test lan::tests::.* FAILED$' "$OUT/test-$1.txt") failed"
}
if [ "$FULL" = 1 ]; then
  run_tests lan test-hooks,metrics-db,lan
  run_tests plain test-hooks,metrics-db
  grep -h '^test .* FAILED$' "$OUT/test-lan.txt" "$OUT/test-plain.txt" | head -20
fi

if [ "$LINUX" = 1 ]; then
  # the static program for a node: musl, no dynamic libraries
  sudo apt-get install -y -qq musl-tools > "$OUT/apt-musl.txt" 2>&1
  rustup target add x86_64-unknown-linux-musl > "$OUT/rustup-musl.txt" 2>&1
  s=$(now)
  CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release -p azlin-azci --no-default-features --features metrics-db,lan --target x86_64-unknown-linux-musl > "$OUT/build-musl.txt" 2>&1
  code=$?
  e=$(now)
  note "build musl with lan exit $code seconds $((e - s)) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/build-musl.txt")"
  if [ "$code" = 0 ]; then
    cp target/x86_64-unknown-linux-musl/release/azci "$W/azci-musl"
    strip "$W/azci-musl" 2>/dev/null
    file "$W/azci-musl" | sed 's/^/LANPROOF file: /'
    note "musl binary $(wc -c < "$W/azci-musl") bytes, stripped; ldd: $(ldd "$W/azci-musl" 2>&1 | head -1)"
    cp "$W/azci-musl" "$BIN/azci-x86_64-unknown-linux-musl"
  fi
  # the plan of the owner's devices: with the Mac as a node, without it, and the box alone
  cap 600 bash libs/azci/analysis/release_probe.sh "$W/azci-lan" fleet > "$OUT/fleet.txt" 2>&1
  note "fleet plans exit $?"
  grep '^FLEET' "$OUT/fleet.txt" | grep -e ' summary' -e 'makespan' > "$OUT/fleet-summary.txt" 2>/dev/null
  if [ "$code" = 0 ]; then
    cap 1500 bash libs/azci/lan-smoke.sh "$W/azci-lan-test" "$W/azci-plain" "$W/azci-musl" > "$OUT/smoke.txt" 2>&1
  else
    cap 1500 bash libs/azci/lan-smoke.sh "$W/azci-lan-test" "$W/azci-plain" > "$OUT/smoke.txt" 2>&1
  fi
else
  # the program for a Mac that submits and plans: headless, with the feature
  cp "$W/azci-lan" "$BIN/azci-aarch64-apple-darwin-lan"
  file "$W/azci-lan" | sed 's/^/LANPROOF file: /'
  cap 1500 bash libs/azci/lan-smoke.sh "$W/azci-lan-test" "$W/azci-plain" > "$OUT/smoke.txt" 2>&1
fi
note "smoke exit $? (124 means: it did not end in 25 minutes)"
# if the smoke was killed, its own copy at the end did not run: take the files of its folder here
mkdir -p "$OUT/smoke-files"
for f in target/azci-lan-smoke-*/*.log target/azci-lan-smoke-*/*.txt target/azci-lan-smoke-*/*.json; do [ -f "$f" ] && cp "$f" "$OUT/smoke-files/"; done
grep '^LAN ' "$OUT/smoke.txt" | sed 's/^/LANPROOF smoke: /'
