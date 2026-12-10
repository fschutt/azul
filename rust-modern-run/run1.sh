#!/usr/bin/env bash
# rust-modern run 1 (ci-wip/rust-modern, never lands): edition 2024 and resolver 3 measured on a copy of master.
# One remote run: scripts/remote.sh run ci-wip/rust-modern ubuntu-22.04 'bash rust-modern-run/run1.sh' --codegen --artifacts 'rust-modern-out/*'
# Every step prints "=== STEP <name>: exit N (<s> s, total <s> s)". The numbers are read from the log.
set -u
H=$PWD/rust-modern-run
OUT=$PWD/rust-modern-out
mkdir -p "$OUT"
PY=/usr/bin/python3
GIT="git -c user.email=ci@example.invalid -c user.name=ci"
ENGINE="-p azul-css -p azul-core -p azul-layout -p azul-doc -p azul-dll"
APPS="--workspace --exclude azul-css --exclude azul-core --exclude azul-layout --exclude azul-doc --exclude azul-dll --exclude webrender --exclude webrender_api --exclude webrender_build --exclude wr_azul_glyph_rasterizer --exclude swgl_shaders"
WR="-p webrender -p webrender_api -p webrender_build -p wr_azul_glyph_rasterizer -p swgl_shaders"

step() { # name, command words...
  local name="$1" t0=$SECONDS rc
  shift
  echo "--- STEP $name begins at ${SECONDS} s"
  "$@"
  rc=$?
  echo "=== STEP $name: exit $rc ($((SECONDS - t0)) s, total ${SECONDS} s)"
  return 0
}

env_info() {
  rustc -Vv; cargo -V; nproc; free -g | head -2; df -h / /mnt | tail -2; git rev-parse HEAD
  echo "rust-toolchain.toml:"; cat rust-toolchain.toml | grep -v '^#'
  echo "root manifest resolver line:"; grep -n '^resolver' Cargo.toml
  echo "Cargo.lock version line:"; head -4 Cargo.lock
  echo "supply-chain config:"; head -12 supply-chain/config.toml
}
prepare() {
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/lib/android /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/share/boost 2>/dev/null || true
  sudo fallocate -l 12G /mnt/azul-swap && sudo chmod 600 /mnt/azul-swap && sudo mkswap /mnt/azul-swap >/dev/null && sudo swapon /mnt/azul-swap
  sudo apt-get update -qq || true
  sudo apt-get install -y -qq clang libclang-dev cmake pkg-config libasound2-dev libudev-dev libssl-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libx11-dev libxext-dev libdbus-1-dev >/dev/null 2>&1 || true
  df -h / /mnt | tail -2
  free -g | head -3
  ls target/codegen 2>/dev/null | head -20
  mkdir -p /mnt/codegen_before && cp -a target/codegen/. /mnt/codegen_before/ 2>/dev/null || true
}
meta() {
  cargo metadata --format-version 1 > "$OUT/meta.json" 2> "$OUT/meta.err"
  tail -3 "$OUT/meta.err"
  $PY "$H/meta.py" "$OUT/meta.json"
}
resolver_diff() {
  # What resolver 3 (incompatible-rust-versions = fallback) would change at the next `cargo update`, against resolver 2 (allow).
  # Only the 28 members that name a rust-version steer it, so this is a lower bound.
  cargo update --dry-run --config 'resolver.incompatible-rust-versions="allow"' > "$OUT/update_allow.txt" 2>&1
  cargo update --dry-run --config 'resolver.incompatible-rust-versions="fallback"' > "$OUT/update_fallback.txt" 2>&1
  echo "allow:    $(grep -c -E '^\s+(Updating|Adding|Removing)' "$OUT/update_allow.txt") lines of change"
  echo "fallback: $(grep -c -E '^\s+(Updating|Adding|Removing)' "$OUT/update_fallback.txt") lines of change"
  diff "$OUT/update_allow.txt" "$OUT/update_fallback.txt" | head -60
  tail -3 "$OUT/update_fallback.txt"
  git status --short Cargo.lock
}

# pass <name> <wrapper yes|no> <cargo subcommand words...>: one cargo run, diagnostics as JSON into <name>.tsv
pass() {
  local name="$1" wrap="$2" rc
  shift 2
  if [ "$wrap" = yes ]; then export RUSTC_WORKSPACE_WRAPPER="$H/ws_rustc.sh"; else unset RUSTC_WORKSPACE_WRAPPER; fi
  rm -rf target/cargo-timings
  timeout 55m "$@" --message-format=json 2> "$OUT/$name.err" | $PY "$H/jsonsum.py" "$OUT/$name.tsv"
  rc=${PIPESTATUS[0]}
  unset RUSTC_WORKSPACE_WRAPPER
  echo "cargo exit $rc; stderr: $(wc -l < "$OUT/$name.err") lines; 'Fixed' lines: $(grep -c '^Fixed' "$OUT/$name.err"); unused dependency warnings: $(grep -c 'unused dependenc' "$OUT/$name.err"); could not compile: $(grep -c 'could not compile' "$OUT/$name.err")"
  grep -E 'could not compile|error: failed|error: unable|error\[' "$OUT/$name.err" | sort | uniq -c | sort -rn | head -12
  if [ -f target/cargo-timings/cargo-timing.html ]; then
    cp target/cargo-timings/cargo-timing.html "$OUT/timing_$name.html"
    $PY "$H/timings.py" "$OUT/timing_$name.html" 12
  fi
  $PY "$H/sumtsv.py" "$OUT/$name.tsv" 30
  return $rc
}
commit_fix() { # name
  $GIT add -A -- . ':!rust-modern-out' >/dev/null 2>&1
  $GIT commit -q -m "$1" >/dev/null 2>&1
  $GIT show --stat --format= HEAD | tail -4
  $GIT show --format= HEAD > "$OUT/$1.patch"
  $PY "$H/classify_diff.py" "$OUT/$1.patch"
  gzip -f "$OUT/$1.patch"
}
codegen_diff() {
  diff -ru /mnt/codegen_before target/codegen > "$OUT/codegen_fix.diff" 2>&1
  echo "generated code changed by cargo fix: $(grep -c '^+[^+]' "$OUT/codegen_fix.diff") lines added, $(grep -c '^-[^-]' "$OUT/codegen_fix.diff") removed; files: $(grep -c '^diff ' "$OUT/codegen_fix.diff")"
  $PY "$H/classify_diff.py" <(sed 's#^diff -ru .* target/codegen/\(.*\)$#diff --git a/\1 b/\1#' "$OUT/codegen_fix.diff") 2>&1 | head -30
  gzip -f "$OUT/codegen_fix.diff"
}
bump() {
  $PY "$H/bump.py"
  cargo metadata --format-version 1 > /dev/null 2> "$OUT/bump_meta.err"
  echo "cargo metadata after the bump: exit $?; $(wc -l < "$OUT/bump_meta.err") lines of stderr"
  head -30 "$OUT/bump_meta.err"
  git diff --stat | tail -2
}

step env env_info
step prepare prepare
step meta meta
step resolver_diff resolver_diff

# A: the inventory (edition 2021 as it is, the 2024 migration lints on for the workspace members)
step A_engine pass a_engine yes cargo check --keep-going --all-targets --timings $ENGINE
if [ $SECONDS -lt 3400 ]; then step A_apps pass a_apps yes cargo check --keep-going --all-targets --timings $APPS; else echo "A_apps skipped: $SECONDS s used"; fi

# B: cargo fix --edition (applies the machine fixes; what it cannot fix stays in the tsv)
step B_engine pass b_engine no cargo fix --edition --allow-no-vcs --allow-dirty --keep-going --all-targets $ENGINE
step B_engine_commit commit_fix fix_engine
step B_engine_codegen codegen_diff
if [ $SECONDS -lt 4300 ]; then
  step B_apps pass b_apps no cargo fix --edition --allow-no-vcs --allow-dirty --keep-going --all-targets $APPS
  step B_apps_commit commit_fix fix_apps
else echo "B_apps skipped: $SECONDS s used"; fi

# C: edition 2024 and resolver 3 switched on, plus rust-version everywhere (so the cargo lint unused_dependencies looks at every crate)
step bump bump
step C_engine pass c_engine no cargo check --keep-going --all-targets --timings $ENGINE
if [ $SECONDS -lt 5600 ]; then step C_apps pass c_apps no cargo check --keep-going --all-targets --timings $APPS; else echo "C_apps skipped: $SECONDS s used"; fi

# webrender: 2018 to 2021 (it stays on 2018 in the plan; this is the cost of moving it)
if [ $SECONDS -lt 6300 ]; then
  $GIT stash -q 2>/dev/null || true
  step B_webrender pass b_webrender no cargo fix --edition --allow-no-vcs --allow-dirty --keep-going --all-targets $WR
  git diff --stat | tail -2
fi

echo "outputs:"; ls -la "$OUT" | awk '{print $5, $9}'
echo "total $SECONDS s"
