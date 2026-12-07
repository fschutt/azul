#!/usr/bin/env bash
# One cold, instrumented build on a CI runner. Run it through scripts/remote.sh:
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/compile_time/measure.sh <mode> [name]' \
#       [--codegen] --artifacts 'ct-out/**'
#
# Every build goes to its own target directory, so it is cold. The result lands in ct-out/<name>/:
# cargo's timing report, one line per rustc call (wall time, CPU time, peak memory), the critical path,
# the memory of the runner every 10 seconds, the size and the exported symbols of what was built.
#
# Modes. The CI job whose cargo command it repeats is in brackets.
#   prod        the shipped libazul           (build_lib: --profile prod-release -p azul-dll --features dist)
#   dbg         the azuldbg swap-in           (build_azuldbg)
#   pyext       the Python extension          (build_pyext: --profile pyext --lib --features python-extension)
#   e2edll      the E2E dll                   (build_dll_e2e)
#   pyext-e2e   the E2E Python extension      (build_dll_e2e)
#   devtest     the dev-profile test build    (test_lib: cargo test --no-run, same packages and features)
#   doc         azul-doc, release             (codegen_*: cargo build -r -p azul-doc), then the codegen run
#   custom      the cargo arguments in CT_CARGO_ARGS
# All modes except doc, devtest and custom need the generated bindings: pass --codegen to remote.sh.
#
# Knobs, as environment variables:
#   CT_TOOLCHAIN          rustup toolchain, default 1.100.1 (what CI pins)
#   CT_CONFIG             cargo --config values, one per line
#   CT_RUSTFLAGS          RUSTFLAGS
#   CT_RUSTUP_COMPONENTS  rustup components added to the toolchain, e.g. rustc-codegen-cranelift-preview
#   CT_ENV                VAR=value lines, exported after the CT_CI_ENV reset
#   CT_CI_ENV=1           drop the remote workflow's CARGO_INCREMENTAL=0 and DEBUG=0, so a dev build is as CI had it
#   CT_TIME_PASSES=1      add -Ztime-passes to every rustc call
#   CT_SELF_PROFILE=1     add -Zself-profile to every rustc call and summarise the largest profiles
#   CT_EXTRA_RUSTC_FLAGS  more -Z flags for every rustc call, e.g. "-Zthreads=4"
#   CT_CARGO_EXTRA        more cargo arguments
#   CT_PRE_CMD            a shell command run in the repository root before the build; it may edit the checkout
#   CT_PATCH_RLIB         names of dependencies whose [lib] crate-type is cut to rlib in a copy of their source.
#                         Cargo builds every crate type a dependency lists, so one that lists a cdylib is linked too
#   CT_REBUILD_FILES      files that get a new private function, one rebuild after each
#
# -Z flags reach the pinned stable compiler through RUSTC_BOOTSTRAP, set for that one rustc process only.
set -uo pipefail

mode="${1:?mode}"; name="${2:-$mode}"
root="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$root"
tc="${CT_TOOLCHAIN:-1.100.1}"
out="$root/ct-out/$name"; mkdir -p "$out"
work="${CT_WORK:-$HOME/ct-work}/$name"; mkdir -p "$work"

{
  echo "mode: $mode  name: $name  toolchain: $tc"
  echo "commit: $(git rev-parse --short HEAD)"
  echo "date: $(date -u +%FT%TZ)"
  echo "nproc: $(nproc)"
  free -m
  df -h "$HOME" | tail -1
  uname -srm
  grep -m1 'model name' /proc/cpuinfo || true
} > "$out/machine.txt"

if ! command -v /usr/bin/time >/dev/null; then sudo apt-get install -y time >/dev/null; fi
sudo apt-get update -qq || true
sudo apt-get install -y clang libgl1-mesa-dev libx11-dev libv4l-dev >/dev/null 2>&1 || true

case "$tc" in
  1.100.1) ;;
  *) rustup toolchain install "$tc" --profile minimal >/dev/null 2>&1 || rustup toolchain install "$tc" --profile minimal ;;
esac
for c in ${CT_RUSTUP_COMPONENTS:-}; do rustup component add "$c" --toolchain "$tc"; done
cargo="cargo +$tc"
{ $cargo -V; rustc +"$tc" -vV; } >> "$out/machine.txt"

export CARGO_TARGET_DIR="$work/target"
export CT_LOG="$out/rustc.tsv"; : > "$CT_LOG"
export RUSTC_WRAPPER="$root/scripts/compile_time/rustc_wrap.sh"
export CT_DUMP_ARGS="${CT_DUMP_ARGS:-azul,azul_layout,azul_core,printpdf}"
if [ -n "${CT_RUSTFLAGS:-}" ]; then export RUSTFLAGS="$CT_RUSTFLAGS"; fi
if [ "${CT_CI_ENV:-0}" = 1 ]; then unset CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG; fi
# CT_ENV: VAR=value lines, set after the CT_CI_ENV reset (a variable on the command line would be reset with it)
if [ -n "${CT_ENV:-}" ]; then
  while IFS= read -r line; do [ -n "$line" ] && export "$line"; done <<< "$CT_ENV"
fi
if [ "${CT_TIME_PASSES:-0}" = 1 ]; then export CT_TIME_PASSES_DIR="$work/time-passes"; mkdir -p "$CT_TIME_PASSES_DIR"; fi
if [ "${CT_SELF_PROFILE:-0}" = 1 ]; then export CT_SELF_PROFILE_DIR="$work/self-profile"; mkdir -p "$CT_SELF_PROFILE_DIR"; fi

if [ -n "${CT_PRE_CMD:-}" ]; then bash -c "$CT_PRE_CMD" || exit 2; fi
patch_configs=()
if [ -n "${CT_PATCH_RLIB:-}" ]; then
  $cargo fetch >/dev/null 2>&1 || $cargo fetch
  for c in $CT_PATCH_RLIB; do
    src="$(ls -d "$HOME"/.cargo/registry/src/*/"$c"-[0-9]* | sort -V | tail -n 1)"
    dest="$work/patched/$c"; rm -rf "$dest"; mkdir -p "$work/patched"; cp -r "$src" "$dest"
    python3 - "$dest/Cargo.toml" <<'PY'
import re, sys
p = sys.argv[1]
t = open(p).read()
new, n = re.subn(r'(\[lib\][^\[]*?)crate-type\s*=\s*\[[^\]]*\]', r'\1crate-type = ["rlib"]', t, count=1, flags=re.S)
open(p, "w").write(new)
print(p, "crate-type rewritten" if n else "NO crate-type FOUND")
PY
    patch_configs+=(--config "patch.crates-io.$c.path='$dest'")
  done
fi
configs=()
if [ -n "${CT_CONFIG:-}" ]; then
  while IFS= read -r line; do [ -n "$line" ] && configs+=(--config "$line"); done <<< "$CT_CONFIG"
fi
configs+=(${patch_configs[@]+"${patch_configs[@]}"})
# shellcheck disable=SC2206
extra=(${CT_CARGO_EXTRA:-})

features_devtest="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"
case "$mode" in
  prod)      args=(build --timings --profile prod-release -p azul-dll --features dist) ;;
  dbg)       args=(build --timings --profile prod-release -p azul-dll --features build-dll,debug-server) ;;
  pyext)     args=(build --timings --profile pyext -p azul-dll --lib --features python-extension) ;;
  e2edll)    args=(build --timings --profile e2e-dll -p azul-dll --features build-dll,debug-server,alloc-stats) ;;
  pyext-e2e) args=(build --timings --profile pyext-e2e -p azul-dll --lib --features python-extension,debug-server) ;;
  devtest)   args=(test --timings --no-run -p azul-css -p azul-core -p azul-layout -p webrender -p webrender_build --lib --tests --features "$features_devtest") ;;
  doc)       args=(build --timings -r -p azul-doc) ;;
  custom)    # shellcheck disable=SC2206
             args=(${CT_CARGO_ARGS:?CT_CARGO_ARGS}) ;;
  *) echo "unknown mode $mode" >&2; exit 2 ;;
esac

case "$mode" in doc|devtest|custom) need_codegen=0 ;; *) need_codegen=1 ;; esac
if [ "$need_codegen" = 1 ] && [ ! -f target/codegen/dll_api_internal.rs ]; then
  echo "target/codegen is missing: dispatch with --codegen" >&2; exit 2
fi
if [ -d target/codegen ]; then
  { echo "generated sources (lines):"; find target/codegen -name '*.rs' -size +0 -print0 | xargs -0 wc -l | sort -n | tail -15; } > "$out/generated-lines.txt" 2>/dev/null || true
fi

# memory and load every 10 s, to see what a runner's limit meant
(
  while sleep 10; do
    echo "$(date +%T) $(free -m | awk 'NR==2{printf "used %s MB avail %s MB", $3, $7} NR==3{printf " swap %s MB", $3}') rustc-rss $(ps -axo rss=,comm= | awk '/rustc/ {s+=$1} END {print int(s/1024)}') MB load $(cut -d' ' -f1 /proc/loadavg)"
  done
) > "$out/resources.txt" 2>&1 &
monitor=$!

echo "=== ${args[*]} ${configs[*]:-} ${extra[*]:-}"
start=$(date +%s)
/usr/bin/time -v -o "$out/time-v.txt" $cargo "${args[@]}" ${configs[@]+"${configs[@]}"} ${extra[@]+"${extra[@]}"} 2>&1 | tee "$out/build.log" | tail -n 25
status="${PIPESTATUS[0]}"
end=$(date +%s)
kill "$monitor" 2>/dev/null || true
echo "cargo exit $status, wall $((end - start)) s" | tee -a "$out/summary.txt"

cp "$CARGO_TARGET_DIR"/cargo-timings/cargo-timing.html "$out/cargo-timing.html" 2>/dev/null || true
grep -E 'Elapsed|Maximum resident' "$out/time-v.txt" | tee -a "$out/summary.txt"
awk '{for(i=1;i<=NF;i++) if($i=="used" && $(i+1)+0>m) m=$(i+1)+0} END{print "peak runner memory used: " m " MB"}' "$out/resources.txt" | tee -a "$out/summary.txt"

python3 "$root/scripts/compile_time/timings_report.py" "$out/cargo-timing.html" --ncpu "$(nproc)" --rustc "$CT_LOG" --top 35 > "$out/report.txt" 2>&1 || true
cat "$out/report.txt"
if [ -n "${CT_TIME_PASSES_DIR:-}" ]; then
  python3 "$root/scripts/compile_time/time_passes_report.py" "$CT_TIME_PASSES_DIR" --top 30 > "$out/time-passes.txt" 2>&1 || true
  cat "$out/time-passes.txt"
  tar czf "$out/time-passes.tgz" -C "$CT_TIME_PASSES_DIR" . 2>/dev/null || true
fi

# a second build after a small real change (a new private function) in each file of CT_REBUILD_FILES, one round per file:
# what a CI run with a restored target directory pays when one crate changed
if [ -n "${CT_REBUILD_FILES:-}" ] && [ "$status" = 0 ]; then
  n=0
  for f in $CT_REBUILD_FILES; do
    n=$((n + 1))
    printf '\n#[allow(dead_code)]\nfn __ct_probe_%s() -> u32 {\n    %s\n}\n' "$n" "$RANDOM" >> "$f"
    export CT_LOG="$out/rustc-rebuild$n.tsv"; : > "$CT_LOG"
    rs=$(date +%s)
    /usr/bin/time -v -o "$out/time-v-rebuild$n.txt" $cargo "${args[@]}" ${configs[@]+"${configs[@]}"} ${extra[@]+"${extra[@]}"} 2>&1 | tee "$out/build-rebuild$n.log" | tail -n 5
    re=$(date +%s)
    echo "rebuild $n after a change in $f: wall $((re - rs)) s" | tee -a "$out/summary.txt"
    cp "$CARGO_TARGET_DIR"/cargo-timings/cargo-timing.html "$out/cargo-timing-rebuild$n.html" 2>/dev/null || true
    python3 "$root/scripts/compile_time/timings_report.py" "$out/cargo-timing-rebuild$n.html" --ncpu "$(nproc)" --rustc "$CT_LOG" --top 12 > "$out/report-rebuild$n.txt" 2>&1 || true
    cat "$out/report-rebuild$n.txt"
  done
fi

# -Zself-profile: the largest profiles of the build, summarised by the measureme tool
if [ -n "${CT_SELF_PROFILE_DIR:-}" ]; then
  cargo install --locked --root "$work/measureme" --git https://github.com/rust-lang/measureme --branch stable summarize >/dev/null 2>&1 \
    || cargo install --root "$work/measureme" --git https://github.com/rust-lang/measureme --branch stable summarize 2>&1 | tail -n 5
  for f in $(ls -S "$CT_SELF_PROFILE_DIR"/*.mm_profdata | head -n 8); do
    echo "=== $(basename "$f") ($(du -m "$f" | cut -f1) MB)" >> "$out/self-profile.txt"
    "$work/measureme/bin/summarize" summarize --percent-above 1 "${f%.mm_profdata}" 2>&1 | head -n 45 >> "$out/self-profile.txt"
  done
  cat "$out/self-profile.txt" || true
fi

# what was built
for f in prod-release/libazul.so prod-release/libazul.a pyext/libazul.so pyext-e2e/libazul.so e2e-dll/libazul.so release/azul-doc; do
  p="$CARGO_TARGET_DIR/$f"
  [ -f "$p" ] || continue
  ls -l "$p" | tee -a "$out/summary.txt"
  sha256sum "$p" | tee -a "$out/summary.txt"
  case "$p" in *.so) nm -D --defined-only "$p" | awk '{print $NF}' | LC_ALL=C sort > "$out/exports-$(echo "$f" | tr / _).txt" ;; esac
done

if [ "$mode" = doc ] && [ "$status" = 0 ]; then
  s2=$(date +%s)
  "$CARGO_TARGET_DIR/release/azul-doc" codegen all > "$out/codegen.log" 2>&1
  e2=$(date +%s)
  echo "azul-doc codegen all: $((e2 - s2)) s" | tee -a "$out/summary.txt"
  # one digest of the whole generated tree, to compare binaries built in different ways
  (cd target/codegen && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum | sed 's/ .*//; s/^/codegen tree digest: /') | tee -a "$out/summary.txt"
  { echo "generated sources (lines):"; find target/codegen -name '*.rs' -size +0 -print0 | xargs -0 wc -l | sort -n | tail -15; } > "$out/generated-lines.txt"
  { echo "files by kind:"; find target/codegen -type f | sed 's/.*\.//' | sort | uniq -c | sort -rn | head; du -sh target/codegen; } >> "$out/generated-lines.txt"
fi
cat "$out/generated-lines.txt" 2>/dev/null || true
exit 0
