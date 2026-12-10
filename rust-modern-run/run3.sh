#!/usr/bin/env bash
# rust-modern run 3 (ci-wip/rust-modern, never lands): the 2024 tree, built from the run 1 `cargo fix` patches plus the generator edits.
# scripts/remote.sh run <sha> ubuntu-22.04 'bash rust-modern-run/run3.sh' --codegen --artifacts 'rust-modern-out/*'
# Order: apply (2021-clean) -> check at 2021 -> tests at 2021 -> bump -> check at 2024 -> tests at 2024 -> clippy census -> machete -> cross targets.
# Every step prints "=== STEP <name>: exit N (<s> s, total <s> s)". Time guards on $SECONDS keep the run under about 110 minutes.
set -u
H=$PWD/rust-modern-run
OUT=$PWD/rust-modern-out
mkdir -p "$OUT"
PY=/usr/bin/python3
GIT="git -c user.email=ci@example.invalid -c user.name=ci"
ENGINE="-p azul-css -p azul-core -p azul-layout -p azul-doc -p azul-dll"
APPS="--workspace --exclude azul-css --exclude azul-core --exclude azul-layout --exclude azul-doc --exclude azul-dll --exclude webrender --exclude webrender_api --exclude webrender_build --exclude wr_azul_glyph_rasterizer --exclude swgl_shaders"
TESTS="-p azul-css -p azul-core -p azul-layout --lib"
# lints counted in the clippy census (warn): the new ones of 1.92 to 1.100 and the idiom lints this plan is about
LINTS="-W clippy::collapsible_if -W clippy::collapsible_else_if -W clippy::unnecessary_map_or -W clippy::manual_let_else -W clippy::uninlined_format_args \
 -W clippy::manual_is_multiple_of -W clippy::manual_div_ceil -W clippy::manual_midpoint -W clippy::manual_abs_diff -W clippy::manual_inspect -W clippy::manual_ok_err \
 -W clippy::manual_option_zip -W clippy::manual_pop_if -W clippy::manual_take -W clippy::manual_checked_ops -W clippy::manual_clear -W clippy::manual_unwrap_or_default \
 -W clippy::chunks_exact_to_as_chunks -W clippy::option_zip_none -W clippy::needless_nonzero_get -W clippy::useless_borrows_in_formatting -W clippy::replace_box \
 -W clippy::redundant_iter_cloned -W clippy::duration_suboptimal_units -W clippy::incompatible_msrv -W clippy::map_unwrap_or -W clippy::derivable_impls \
 -W clippy::allow_attributes -W clippy::allow_attributes_without_reason -W clippy::needless_lifetimes -W clippy::elidable_lifetime_names -W clippy::legacy_numeric_constants \
 -W clippy::cloned_instead_of_copied -W clippy::unnecessary_semicolon"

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
  rustc -Vv | head -6; cargo -V; cargo clippy -V; nproc; free -g | head -2; git rev-parse HEAD
  grep -n '^resolver' Cargo.toml; grep -c . rust-toolchain.toml
}
prepare() {
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/lib/android /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/share/boost 2>/dev/null || true
  sudo fallocate -l 12G /mnt/azul-swap && sudo chmod 600 /mnt/azul-swap && sudo mkswap /mnt/azul-swap >/dev/null && sudo swapon /mnt/azul-swap
  sudo apt-get update -qq || true
  sudo apt-get install -y -qq clang libclang-dev cmake pkg-config libasound2-dev libudev-dev libssl-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libx11-dev libxext-dev libdbus-1-dev gcc-mingw-w64-x86-64 >/dev/null 2>&1 || true
  df -h / /mnt | tail -2
  ls target/codegen 2>/dev/null | head -20
  echo "generated code, attribute spelling (the generator edit):"
  grep -c 'unsafe(no_mangle)' target/codegen/dll_api_internal.rs; grep -c ', no_mangle)' target/codegen/dll_api_internal.rs
  grep -n 'extern "C" {' target/codegen/dll_api_external.rs 2>/dev/null | head -3
}

pass() { # name, wrapper yes|no, cargo words (the json flag is appended)
  local name="$1" wrap="$2" rc
  shift 2
  if [ "$wrap" = yes ]; then export RUSTC_WORKSPACE_WRAPPER="$H/ws_rustc.sh"; else unset RUSTC_WORKSPACE_WRAPPER; fi
  rm -rf target/cargo-timings
  timeout ${PASS_TIMEOUT:-55m} "$@" --message-format=json 2> "$OUT/$name.err" | tee >(grep -F '"tail_expr_drop_order"' > "$OUT/$name.tail.json") | $PY "$H/jsonsum.py" "$OUT/$name.tsv"
  rc=${PIPESTATUS[0]}
  unset RUSTC_WORKSPACE_WRAPPER
  pass_report "$name" $rc
  return $rc
}
passc() { # like pass, for a command that already carries --message-format=json (clippy: the flag goes before `--`)
  local name="$1" rc
  shift 1
  unset RUSTC_WORKSPACE_WRAPPER
  rm -rf target/cargo-timings
  timeout ${PASS_TIMEOUT:-55m} "$@" 2> "$OUT/$name.err" | $PY "$H/jsonsum.py" "$OUT/$name.tsv"
  rc=${PIPESTATUS[0]}
  pass_report "$name" $rc
  return $rc
}
pass_report() {
  local name="$1" rc="$2"
  echo "cargo exit $rc; stderr: $(wc -l < "$OUT/$name.err") lines; unused dependency warnings: $(grep -c 'unused dependenc' "$OUT/$name.err"); could not compile: $(grep -c 'could not compile' "$OUT/$name.err")"
  grep -E 'could not compile|error: failed|error: unable|error\[' "$OUT/$name.err" | sort | uniq -c | sort -rn | head -12
  if [ -f target/cargo-timings/cargo-timing.html ]; then
    cp target/cargo-timings/cargo-timing.html "$OUT/timing_$name.html"
    $PY "$H/timings.py" "$OUT/timing_$name.html" 8
  fi
  $PY "$H/sumtsv2.py" "$OUT/$name.tsv" 40
  if [ -s "$OUT/$name.tail.json" ]; then $PY "$H/tail_classify.py" "$OUT/$name.tail.json" 14; fi
}

apply2021() {
  gunzip -c "$H/fix_engine.patch.gz" | git apply --whitespace=nowarn && echo "engine patch applied (108 files)"
  gunzip -c "$H/fix_apps.patch.gz" | git apply --whitespace=nowarn && echo "apps patch applied (65 files)"
  $PY "$H/fix_macros.py"
  $PY "$H/sweep.py"
  $GIT add -A -- . ':!rust-modern-out' >/dev/null 2>&1
  $GIT commit -q -m "2021-clean" >/dev/null 2>&1
  git show --stat --format= HEAD | tail -2
  $PY "$H/classify_diff.py" <(git show --format= HEAD) 2>&1 | head -40
}
fmtcheck() { cargo fmt --all -- --check > "$OUT/fmt_$1.txt" 2>&1; echo "cargo fmt --check ($1): exit $?, files with a diff: $(grep -c '^Diff in' "$OUT/fmt_$1.txt")"; head -5 "$OUT/fmt_$1.txt"; }
bump() {
  $PY "$H/bump3.py"
  cargo metadata --format-version 1 > /dev/null 2> "$OUT/bump_meta.err"
  echo "cargo metadata after the bump: exit $?; $(wc -l < "$OUT/bump_meta.err") lines of stderr"
  head -12 "$OUT/bump_meta.err"
  git diff --stat | tail -1
  git status --short Cargo.lock | head -3
}
tests() { # name
  timeout 25m cargo test $TESTS --no-fail-fast > "$OUT/test_$1.log" 2>&1
  echo "cargo test exit $?"
  $PY "$H/testsum.py" "$OUT/test_$1.log" "$OUT/failed_$1.txt"
  grep -E '^error(\[|:)' "$OUT/test_$1.log" | sort | uniq -c | sort -rn | head -8
}
doctests() {
  timeout 15m cargo test --doc -p azul-css -p azul-core -p azul-layout > "$OUT/doctest_$1.log" 2>&1
  echo "cargo test --doc exit $?"
  $PY "$H/testsum.py" "$OUT/doctest_$1.log" "$OUT/failed_doc_$1.txt"
}
gen_tests() { timeout 15m cargo test -p azul-doc --lib -- abi_guard 2>&1 | tail -8; }
machete() {
  cargo install cargo-machete --locked 2>&1 | tail -1
  cargo machete 2>&1 | tee "$OUT/machete.txt" | tail -40
  echo "machete: $(grep -c '^  *[a-z_0-9-]*$' "$OUT/machete.txt") dependency names listed"
}
cross() { # target
  local t="$1"
  rustup target add "$t" 2>&1 | tail -1
  PASS_TIMEOUT=12m pass "cross_$(echo "$t" | tr -c 'a-z0-9\n' '_')" no cargo check -p azul-dll --target "$t" --keep-going
}

step env env_info
step prepare prepare
step apply2021 apply2021
step fmt21 fmtcheck 2021
step A2_engine pass a2_engine yes cargo check --keep-going --all-targets --timings $ENGINE
if [ $SECONDS -lt 2400 ]; then step A2_apps pass a2_apps yes cargo check --keep-going --all-targets --timings $APPS; fi
if [ $SECONDS -lt 2800 ]; then step T21 tests 2021; fi

step bump bump
step fmt24 fmtcheck 2024
step C3_engine pass c3_engine no cargo check --keep-going --all-targets --timings $ENGINE
if [ $SECONDS -lt 3800 ]; then step C3_apps pass c3_apps no cargo check --keep-going --all-targets --timings $APPS; fi
if [ $SECONDS -lt 4300 ]; then step T24 tests 2024; fi
if [ $SECONDS -lt 4700 ]; then step D24 doctests 2024; fi
if [ $SECONDS -lt 4900 ]; then step G24 gen_tests; fi
echo "failed tests only at 2024:"; comm -13 "$OUT/failed_2021.txt" "$OUT/failed_2024.txt" 2>/dev/null | head -20
echo "failed tests only at 2021:"; comm -23 "$OUT/failed_2021.txt" "$OUT/failed_2024.txt" 2>/dev/null | head -20

if [ $SECONDS -lt 5200 ]; then step K24_engine passc k24_engine cargo clippy --keep-going --all-targets --message-format=json $ENGINE -- $LINTS; fi
if [ $SECONDS -lt 5800 ]; then step K24_apps passc k24_apps cargo clippy --keep-going --all-targets --message-format=json $APPS -- $LINTS; fi
if [ $SECONDS -lt 6100 ]; then step machete machete; fi
for t in x86_64-pc-windows-gnu aarch64-apple-darwin aarch64-linux-android aarch64-apple-ios; do
  if [ $SECONDS -lt 6500 ]; then step "cross_$t" cross "$t"; else echo "cross $t skipped: $SECONDS s used"; fi
done

echo "outputs:"; ls -la "$OUT" | awk '{print $5, $9}'
echo "total $SECONDS s"
