#!/usr/bin/env bash
# rust-modern run 2 (ci-wip/rust-modern, never lands): compiler and cargo flags on the compile of the CI unit-test job.
# scripts/remote.sh run <sha> ubuntu-22.04 'bash rust-modern-run/run2.sh' --artifacts 'rust-modern-out/*'
# Workload: cargo test -p azul-css -p azul-core -p azul-layout --lib --no-run (the shape of the CI unit job, without the integration tests),
# cold, one fresh target directory per variant, dev profile with debuginfo off (the runner sets CARGO_PROFILE_*_DEBUG=0).
# Every step prints "=== STEP <name>: exit N (...)". The table of variants is printed at the end and after each variant.
set -u
H=$PWD/rust-modern-run
OUT=$PWD/rust-modern-out
mkdir -p "$OUT"
PY=/usr/bin/python3
TG=$HOME/rm_targets
mkdir -p "$TG"
WORK="-p azul-css -p azul-core -p azul-layout --lib"
HMU_CRATES="${HMU_CRATES:-}"
TABLE="$OUT/variants.txt"
: > "$TABLE"

step() {
  local name="$1" t0=$SECONDS rc
  shift
  echo "--- STEP $name begins at ${SECONDS} s"
  "$@"
  rc=$?
  echo "=== STEP $name: exit $rc ($((SECONDS - t0)) s, total ${SECONDS} s)"
  return 0
}

prepare() {
  rustc -Vv; cargo -V; nproc; free -g | head -2; git rev-parse HEAD
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/lib/android /usr/local/.ghcup /opt/hostedtoolcache/CodeQL /usr/local/share/boost 2>/dev/null || true
  rm -rf target 2>/dev/null || true
  sudo apt-get install -y -qq time >/dev/null 2>&1 || true
  df -h / /mnt | tail -2
  ls -la /usr/bin/time
}
toolchains() {
  rustup toolchain install nightly --profile minimal -c rustc-codegen-cranelift-preview --no-self-update 2>&1 | tail -4
  rustup toolchain list
  cargo +nightly -V
  rustc +nightly -Vv | head -5
  rustup component list --toolchain nightly 2>/dev/null | grep -i -E 'cranelift' | head
  echo "stable default frontend threads: sequential; nightly default: 2 (blog 2026-11-16)"
}
fetch() { cargo fetch 2>&1 | tail -2; }

# variant <name> <toolchain: stable|nightly> <RUSTFLAGS> <extra cargo words...>
variant() {
  local name="$1" tc="$2" rf="$3" t0 rc wall size units
  shift 3
  export CARGO_TARGET_DIR=$TG/tgt_$name
  rm -rf "$CARGO_TARGET_DIR"
  local tcw=""
  if [ "$tc" = nightly ]; then tcw="+nightly"; fi
  t0=$SECONDS
  RUSTFLAGS="$rf" "${TIMEBIN[@]}" cargo $tcw "$@" test $WORK --no-run --timings 2> "$OUT/v_$name.err"
  rc=$?
  wall=$((SECONDS - t0))
  cp "$CARGO_TARGET_DIR/cargo-timings/cargo-timing.html" "$OUT/timing_$name.html" 2>/dev/null && $PY "$H/timings.py" "$OUT/timing_$name.html" 6
  size=$(du -sm "$CARGO_TARGET_DIR" | cut -f1)
  units=$(grep -c '^ *Compiling' "$OUT/v_$name.err")
  local tl
  tl=$(grep '^TIME' "$OUT/v_$name.err" | tail -1)
  echo "VARIANT $name exit=$rc wall=${wall}s units=$units target=${size}MB $tl rustflags='$rf' extra='$*'" | tee -a "$TABLE"
  if [ $rc -ne 0 ]; then grep -E '^error' "$OUT/v_$name.err" | sort | uniq -c | sort -rn | head -6; fi
  unset CARGO_TARGET_DIR
  return $rc
}

if [ -x /usr/bin/time ]; then TIMEBIN=(/usr/bin/time -f "TIME wall=%e user=%U sys=%S maxrss_kb=%M"); else TIMEBIN=(env); fi
# the frontend thread flag: --jobs-frontend on the nightly of late 2026, -Zthreads before
fe() { if rustc +nightly -Zunstable-options --jobs-frontend=1 -vV >/dev/null 2>&1; then echo "-Zunstable-options --jobs-frontend=$1"; else echo "-Zthreads=$1"; fi; }
step prepare prepare
step toolchains toolchains
step fetch fetch

step v_s0_stable variant s0 stable ""
step v_s1_build_override variant s1 stable "" --config 'profile.dev.build-override.opt-level=3' --config 'profile.test.build-override.opt-level=3'
step v_n1_nightly_default variant n1 nightly ""
step v_n2_nightly_frontend1 variant n2 nightly "$(fe 1)"
step v_n3_nightly_frontend4 variant n3 nightly "$(fe 4)"
step v_n4_cranelift variant n4 nightly "" -Zcodegen-backend --config 'profile.dev.codegen-backend="cranelift"' --config 'profile.test.codegen-backend="cranelift"'

if [ -z "$HMU_CRATES" ] && [ -f "$OUT/timing_n1.html" ]; then HMU_CRATES=$($PY "$H/pick.py" "$OUT/timing_n1.html" 4); fi
echo "hint-mostly-unused candidates: $HMU_CRATES"
if [ -n "$HMU_CRATES" ] && [ $SECONDS -lt 5000 ]; then
  HM=()
  for c in $HMU_CRATES; do
    HM+=(--config "profile.dev.package.$c.hint-mostly-unused=true" --config "profile.test.package.$c.hint-mostly-unused=true")
  done
  step v_n5_hint_mostly_unused variant n5 nightly "" -Zprofile-hint-mostly-unused "${HM[@]}"
fi
if [ $SECONDS -lt 5200 ]; then
  step v_n6_cranelift_frontend4 variant n6 nightly "$(fe 4)" -Zcodegen-backend --config 'profile.dev.codegen-backend="cranelift"' --config 'profile.test.codegen-backend="cranelift"'
fi

echo; echo "== table of variants"; cat "$TABLE"
echo "== check of the cranelift build: does a test binary run? (azul-css lib tests, cranelift objects)"
profile_passes() {
  export CARGO_TARGET_DIR=$TG/tgt_n1
  touch css/src/lib.rs core/src/lib.rs layout/src/lib.rs
  RUSTC_WORKSPACE_WRAPPER="$H/ws2.sh" cargo +nightly test $WORK --no-run 2> "$OUT/passes.err"
  echo "exit $?"
  $PY "$H/tp.py" "$OUT/passes.err" 12
  unset CARGO_TARGET_DIR
}
step profile_passes profile_passes

llvm_lines() {
  cargo install cargo-llvm-lines --locked 2>&1 | tail -2
  export CARGO_TARGET_DIR=$TG/tgt_s0
  for p in azul-css azul-core azul-layout; do
    echo "== cargo llvm-lines -p $p --lib (dev profile, opt-level 0): the 22 biggest functions by LLVM lines"
    timeout 25m cargo llvm-lines -p $p --lib 2> "$OUT/llvm_lines_$p.err" | head -26 | cut -c1-200
  done
  unset CARGO_TARGET_DIR
}
if [ $SECONDS -lt 5600 ]; then step llvm_lines llvm_lines; else echo "llvm_lines skipped: $SECONDS s used"; fi

cranelift_run() {
  export CARGO_TARGET_DIR=$TG/tgt_n4
  timeout 20m cargo +nightly -Zcodegen-backend test -p azul-css --lib --config 'profile.dev.codegen-backend="cranelift"' --config 'profile.test.codegen-backend="cranelift"' 2>&1 | tail -6
  unset CARGO_TARGET_DIR
}
if [ $SECONDS -lt 6200 ]; then step cranelift_run cranelift_run; fi

echo "outputs:"; ls -la "$OUT" | awk '{print $5, $9}'
echo "total $SECONDS s"
