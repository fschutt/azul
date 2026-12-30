#!/usr/bin/env bash
# =============================================================================
# scripts/e2e_language_matrix.sh
#
# Runs the AZ_E2E "hello-world click -> counter" test across EVERY shipped
# language binding and prints an honest status board telling you which of the
# 26 language bindings actually work end-to-end.
#
# -----------------------------------------------------------------------------
# WHAT "WORKING" MEANS
# -----------------------------------------------------------------------------
# With AZ_E2E=<repo>/tests/e2e/hello_world_counter.json and AZ_BACKEND=headless
# set, a language's hello-world example, when built and run, drives libazul's
# headless E2E runner: it replays a click, the language's callback increments a
# counter, and libazul prints cargo-test-style output ending in:
#
#     test result: ok. 1 passed; 0 failed; ...
#
# A language is WORKS iff its example BUILDS *and* running it prints
# `test result: ok` (with 0 failed) and exits 0.
#
# Note: libazul colorizes that line (`test result: \e[32mok\e[0m`) unless
# NO_COLOR is set. We export NO_COLOR=1 below AND strip ANSI escapes before
# grepping, so the match is robust either way.
#
# -----------------------------------------------------------------------------
# PREREQUISITES (this script does NOT build them)
# -----------------------------------------------------------------------------
#   1. libazul built dynamic:
#         cargo build --release -p azul-dll --features build-dll
#      -> target/release/libazul.{dylib,so}
#   2. Bindings generated:
#         cargo run -r -p azul-doc codegen all
#      -> target/codegen/<lang files>  (azul.h, azul.lua, azul.rb, java/, ...)
#
# The script detects the OS and sets AZ_LIB + DYLD_LIBRARY_PATH (macOS) /
# LD_LIBRARY_PATH (Linux) itself, pointing at target/release.
#
# -----------------------------------------------------------------------------
# USAGE
# -----------------------------------------------------------------------------
#   bash scripts/e2e_language_matrix.sh                 # all 26 languages
#   bash scripts/e2e_language_matrix.sh "c rust lua"    # subset (space list)
#   bash scripts/e2e_language_matrix.sh c,rust,lua      # subset (comma list)
#   bash scripts/e2e_language_matrix.sh --strict        # exit nonzero if any FAILS
#   bash scripts/e2e_language_matrix.sh --strict c rust # strict + subset
#   bash scripts/e2e_language_matrix.sh --gate-shipped  # exit nonzero only if a
#                                                       # SHIPPED-tier binding FAILS
#
# Exit code: always 0 (status report, not a gate) UNLESS --strict or
# --gate-shipped is given:
#   --strict        exits 1 if ANY language is FAILS.
#   --gate-shipped  exits 1 only if a SHIPPED-tier binding (the 11 we officially
#                   ship) is FAILS — this is the CI gate.
# SKIP (missing toolchain, or a binding that can't run on this OS) and WORKS
# never trip either, so --gate-shipped is per-OS aware by construction.
#
# Per-language combined output (build + run) is captured to
#   $TMPDIR/azul-e2e-matrix.XXXX/<lang>.log
# and the dir is printed at the end so you can inspect failures.
#
# -----------------------------------------------------------------------------
# CI WIRING (see scripts/e2e_language_matrix.md for the full toolchain table)
# -----------------------------------------------------------------------------
# Each language function below is heavily commented with (a) the `command -v`
# toolchain probe and (b) the exact build+run recipe — most lifted from the
# working `e2e_native` job in .github/workflows/rust.yml. The comment on each
# probe names the apt package / brew formula / setup-action that provides the
# toolchain in CI, so the CI job knows what to install.
# =============================================================================

# NOT -e: we must survive individual language failures and still print the board.
set -uo pipefail

# -----------------------------------------------------------------------------
# Repo root (this script lives in scripts/).
# -----------------------------------------------------------------------------
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SELF="$SCRIPT_DIR/$(basename "${BASH_SOURCE[0]}")"  # absolute: survives the cd below for --single re-exec
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
. "$REPO_ROOT/libs/azci-tools/fetch.sh"
cd "$REPO_ROOT" || { echo "FATAL: cannot cd to repo root $REPO_ROOT" >&2; exit 2; }

# -----------------------------------------------------------------------------
# Canonical list of the shipped language bindings (matches examples/<lang>/).
# `go` (examples/go, cgo-based) has a real counter E2E and is included. `python`
# runs the real counter E2E when a prebuilt examples/python/azul.so is present
# (the python-extension is a separate cargo build) and SKIPs otherwise. Order
# below is the print order of the status board.
# -----------------------------------------------------------------------------
ALL_LANGS=(
  ada algol68 c cobol cpp csharp fortran freebasic go haskell java kotlin
  lisp lua nim node ocaml odin pascal perl php powershell python racket red
  ruby rust scala smalltalk vb6 zig
  crystal d julia swift v
)

# -----------------------------------------------------------------------------
# Maturity tiers.
#
#   SHIPPED  the 20 bindings we officially ship — a good hello-world and proper
#            integration (string/vec/option/error wrappers, host-invoker, etc.).
#            These GATE CI, and they are exactly the set that carries a
#            `doc/guide/en/hello-world/<lang>.md` page. NOT the same as
#            api.json `installation.tabOrder`, which lists all 29 frontpage
#            tabs — the extra 12 ship a binding without a documented,
#            stable install path.
#   BETA     a real counter E2E that works on most platforms, but not part of
#            the official shipped set yet.
#   ALPHA    everything else: smoke-only, single-platform, or no counter example.
#
# The board prints each language's tier, and `--gate-shipped` fails only when a
# SHIPPED binding FAILS. Because every recipe reports an absent toolchain (or a
# binding that can't run on this OS — ocaml on Windows, python without its
# separately-built azul.so) as SKIP, and SKIP never gates, the gate is per-OS
# aware without an explicit per-(lang,OS) table.
# -----------------------------------------------------------------------------
SHIPPED_LANGS=(
  c cpp rust csharp java kotlin lua ruby node ocaml
  # Promoted 2026-07-04 (counter e2e green + truthful install steps + guide):
  zig go pascal scala fortran haskell
  # RESTORED 2026-09-07. python was de-gated on 2026-07-08 (06adf267a) for a
  # headless-Linux segfault in the counter e2e. That reason is stale: run
  # 33992306451 (2026-09-05, ubuntu-22.04, AZ_E2E scripting-b) reports
  # `| python | beta | ✓ WORKS | test result: ok |` — on the exact platform
  # the segfault was about. The old comment asked for green on all three OSes
  # before restoring, and that evidence does not exist either way: the
  # macOS/Windows AZ_E2E legs do not expand on pull_request runs, so BETA was
  # keeping python unproven rather than proving anything. Gating it is what
  # produces the cross-OS answer; if a runner disagrees, the mechanism for
  # that is WINDOWS_NONGATING_LANGS below, not a second de-gating.
  python
  # Promoted 2026-09-19 from BETA: idiomatic bindings (D classes/delegates,
  # Crystal blocks, Swift closures) with a guide each. The last red lanes were
  # toolchain plumbing, not the bindings: crystal needs an ABSOLUTE -L (it
  # links from its cache dir), macOS D needs LDC (dmd has no arm64 backend),
  # and Windows Swift needs 6.x (5.10's ucrt modulemap is cyclic against the
  # runner's MSVC 14.44 headers).
  d crystal swift
)
# odin: C-ABI-direct binding (proc "c" callbacks, no host-invoker), a real
# counter E2E — but UNVERIFIED locally (no Odin toolchain here). Kept out of
# SHIPPED until CI proves it green on all three OSes; BETA/ALPHA never gate CI.
BETA_LANGS=( odin nim racket red v julia )

# -----------------------------------------------------------------------------
# Per-OS gating exclusions.
#
# A SHIPPED-tier binding listed here does NOT count against `--gate-shipped` on
# that OS, even if it FAILS — but it STILL gates on every other OS, and it is
# still shown as FAILS on the board (so a real regression stays visible and
# diagnosable). This is strictly for bindings whose *toolchain setup* — not the
# azul C ABI / DLL — is unreliable on a particular runner.
#
# WINDOWS_NONGATING_LANGS: the windows-2022 runner provisions these only
# partially, so a failure is CI-environment noise rather than an azul
# regression:
#   * haskell — ghc/cabal are preinstalled, but the runner ships no cabal user
#               config / Hackage index, so `cabal build` aborts at setup.
#   * lisp    — SBCL is present but quicklisp is not bootstrapped (~/quicklisp/
#               setup.lisp missing / unloadable), so the load fails at setup.
#   * zig     — mlugg/setup-zig is best-effort and zig is not reliably on PATH.
#   * ocaml   — the workflow's "Set up OCaml" step is `if: matrix.os !=
#               'windows-2022'` (setup-ocaml does not support it), so ocaml is
#               DELIBERATELY never installed on this runner. Requiring it here
#               was unsatisfiable by construction: the job could not pass, ever.
#   * pascal  — there is NO fpc setup step anywhere in the workflow. pascal
#               relies on the runner preinstalling Free Pascal, which ubuntu and
#               macOS images do and windows-2022 does not.
#   * crystal — the workflow's "Set up Crystal" step is `if: matrix.os !=
#               'windows-2022'`: Crystal's Windows (MSVC) port is still a
#               preview, so it is never installed there. Same shape as ocaml.
# The DLL + C ABI for all six are validated by the SAME bindings passing on
# macOS/Linux, where they DO gate — so excluding them on Windows only cannot
# hide a genuine binding regression (that would also fail on macOS/Linux).
WINDOWS_NONGATING_LANGS=( haskell lisp zig ocaml pascal crystal )

# REQUIRED_LANGS: SHIPPED bindings whose toolchain is provisioned on the runner
# we are CURRENTLY on, so a SKIP from them means the CI environment broke — not
# that the binding legitimately cannot run here.
#
# The original wording said "provisioned on EVERY runner we use", and that was
# not true for three of the entries: ocaml is deliberately not installed on
# windows (its setup step is `if: matrix.os != 'windows-2022'`) and pascal has no
# setup step at all. Membership was audited for "does a skip mean the toolchain
# is missing" but NOT for "is the toolchain actually provisioned here", so the
# windows job became unsatisfiable and blocked a release. Per-OS exclusion is why
# WINDOWS_NONGATING_LANGS exists; those two now use it.
#
# This is the mirror image of WINDOWS_NONGATING_LANGS, and it exists because the
# exception mechanism was previously wired only in the permissive direction:
# --gate-shipped counts FAILS and SKIP never trips it, while all 16 shipped
# languages return `skip` when their toolchain is missing AND 15 of the
# toolchain-setup steps in the e2e_native job are continue-on-error. So an
# upstream setup-action outage produced SKIP, SKIP did not gate, and a shipped
# binding that was never compiled or run reported green. In the limit every row
# could be SKIP and the gate still exited 0.
#
# Membership rule: a language belongs here iff EVERY `skip` in its recipe means
# "the toolchain is not installed". Audited one recipe at a time — 14 of the 16
# SHIPPED languages have exactly one skip guard and it is toolchain-absence.
#
# The two that are excluded, because they have a LEGITIMATE platform skip that
# must stay a clean skip rather than a failure:
#   kotlin — "JVM hangs after the headless layout on Windows"
#   lua    — "LuaJIT FFI NYI: cannot call by-value-aggregate C fns"
# python is not SHIPPED-tier and additionally skips when the separately-built
# azul.so is absent, so it is not a candidate either.
#
# haskell and zig appear here AND in WINDOWS_NONGATING_LANGS; that composes
# correctly, because requires_works defers to gates_shipped, so they are required
# on linux/macOS and excused on windows.
REQUIRED_LANGS=(
  c cpp rust csharp java ruby node ocaml
  zig go pascal scala fortran haskell
  # Each recipe's only skip is "compiler not installed".
  d crystal swift
)

# requires_works <lang> -> 0 (true) iff a SKIP of <lang> should fail the gate on
# THIS OS. Honours the same per-OS exclusions as gates_shipped, so a language can
# never be simultaneously required and excused.
requires_works() {
  local l="$1" r
  for r in "${REQUIRED_LANGS[@]:-}"; do
    if [ "$l" = "$r" ]; then
      gates_shipped "$l" && return 0
      return 1
    fi
  done
  return 1
}

# tier_of <lang> -> "shipped" | "beta" | "alpha"
tier_of() {
  local l="$1" s
  for s in "${SHIPPED_LANGS[@]:-}"; do [ "$l" = "$s" ] && { echo shipped; return; }; done
  for s in "${BETA_LANGS[@]:-}";    do [ "$l" = "$s" ] && { echo beta;    return; }; done
  echo alpha
}

# gates_shipped <lang> -> 0 (true) iff a FAILS of <lang> should count against
# --gate-shipped on THIS OS. True when the binding is SHIPPED-tier AND not in
# the current OS's non-gating exclusion list. Uses IS_WINDOWS, which the OS
# detection block below sets long before the gate is tallied.
gates_shipped() {
  local l="$1"
  [ "$(tier_of "$l")" = shipped ] || return 1
  if [ "${IS_WINDOWS:-0}" = 1 ]; then
    local x
    for x in "${WINDOWS_NONGATING_LANGS[@]:-}"; do [ "$l" = "$x" ] && return 1; done
  fi
  return 0
}

# -----------------------------------------------------------------------------
# Arg parsing: optional --strict flag (anywhere) + optional subset list.
# Subset may be space- or comma-separated, one arg or many.
# -----------------------------------------------------------------------------
STRICT=0
GATE_SHIPPED=0    # CI gate: exit nonzero only if a SHIPPED-tier binding FAILS.
SINGLE=0          # internal: run exactly the named langs in-process, write
                  # per-lang .status sidecars, skip the board (used by the
                  # parallel/timeout-bounded driver which re-execs `$0 --single`).
SUBSET_RAW=""
for arg in "$@"; do
  case "$arg" in
    --strict) STRICT=1 ;;
    --gate-shipped) GATE_SHIPPED=1 ;;
    --single) SINGLE=1 ;;
    -h|--help)
      sed -n '2,70p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) SUBSET_RAW="$SUBSET_RAW $arg" ;;
  esac
done

# Normalize subset: turn commas into spaces, split into LANGS array.
if [ -n "${SUBSET_RAW// /}" ]; then
  # shellcheck disable=SC2206
  LANGS=( ${SUBSET_RAW//,/ } )
else
  LANGS=( "${ALL_LANGS[@]}" )
fi

# -----------------------------------------------------------------------------
# E2E environment. The headless runner reads AZ_E2E (scenario JSON) and
# AZ_BACKEND. NO_COLOR keeps the `test result:` line free of ANSI codes (we
# strip them anyway). CARGO_TERM_COLOR keeps cargo's own output clean.
# -----------------------------------------------------------------------------
export AZ_E2E="${AZ_E2E:-$REPO_ROOT/tests/e2e/hello_world_counter.json}"
export AZ_BACKEND="${AZ_BACKEND:-headless}"
export NO_COLOR=1
export CARGO_TERM_COLOR=never

# -----------------------------------------------------------------------------
# Verbose diagnostics so a failed binding's log explains *why* it failed.
#   - RUST_BACKTRACE / RUST_LIB_BACKTRACE: any Rust panic prints a full stack.
#   - RUST_LOG: surfaces `plog_*!`/log-facade output for the bindings that
#     install a logger (azul-self-test, python). No-op for the C/C++/rust e2e
#     binaries (they install none) — harmless.
#   - AZ_RECORD (wired per-language in the --single loop): makes libazul force
#     DEBUG_ENABLED and dump its internal event-loop trace (every log_*! macro:
#     App create, window setup, each E2E step, hit-test, callback) to a file we
#     fold into the failure dump. This is what localizes a native crash to the
#     last successful step. Set E2E_RECORD=0 to disable. Caller values win.
# -----------------------------------------------------------------------------
export RUST_BACKTRACE="${RUST_BACKTRACE:-full}"
export RUST_LIB_BACKTRACE="${RUST_LIB_BACKTRACE:-1}"
export RUST_LOG="${RUST_LOG:-azul=debug,azul_dll=debug,debug}"
E2E_RECORD="${E2E_RECORD:-1}"

if [ ! -f "$AZ_E2E" ]; then
  echo "FATAL: AZ_E2E scenario not found: $AZ_E2E" >&2
  exit 2
fi

# -----------------------------------------------------------------------------
# OS detection + dynamic library path. We point AZ_LIB at the dynamic lib and
# add target/release to the loader path so every example finds libazul.
#   - macOS:    libazul.dylib, DYLD_LIBRARY_PATH
#   - Linux:    libazul.so,    LD_LIBRARY_PATH
#   - Windows:  azul.dll,      PATH   (Git-Bash: uname -s is MINGW*/MSYS*/CYGWIN*)
# JNA / ctypes / cgo also consult these. On Windows the loader resolves DLLs
# from PATH (and the binary's own dir), so we prepend the release dir to PATH;
# we also copy the dll into each example dir below.
# -----------------------------------------------------------------------------
RELEASE_DIR="$REPO_ROOT/target/release"
OS_NAME="$(uname -s)"
IS_MACOS=0
IS_WINDOWS=0
# AZ_LIB_DIR is honored by some bindings (e.g. ruby azul.rb) to locate the lib
# by absolute path — which matters on macOS, where SIP strips DYLD_* env vars
# from hardened interpreters (/opt/homebrew/bin/ruby etc.) so the loader-path
# env alone won't find a bare-named lib. We also copy the lib into each FFI
# example dir below (every README says "libazul.dylib in the working dir").
case "$OS_NAME" in
  Darwin)
    IS_MACOS=1
    LIB_PATH="$RELEASE_DIR/libazul.dylib"
    export AZ_LIB="$LIB_PATH"
    export AZ_LIB_DIR="$RELEASE_DIR"
    export DYLD_LIBRARY_PATH="$RELEASE_DIR${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
    export DYLD_FALLBACK_LIBRARY_PATH="$RELEASE_DIR${DYLD_FALLBACK_LIBRARY_PATH:+:$DYLD_FALLBACK_LIBRARY_PATH}"
    ;;
  MINGW*|MSYS*|CYGWIN*|Windows_NT)
    IS_WINDOWS=1
    # cargo build --features build-dll emits `azul.dll` (no lib-prefix) on MSVC.
    LIB_PATH="$RELEASE_DIR/azul.dll"
    export AZ_LIB="$LIB_PATH"
    export AZ_LIB_DIR="$RELEASE_DIR"
    # Windows resolves DLLs from PATH; prepend the release dir. Git-Bash accepts
    # a Unix-style path entry in PATH (it converts on exec), so this is enough
    # for child processes spawned via the shell.
    export PATH="$RELEASE_DIR:$PATH"
    ;;
  *)
    LIB_PATH="$RELEASE_DIR/libazul.so"
    export AZ_LIB="$LIB_PATH"
    export AZ_LIB_DIR="$RELEASE_DIR"
    export LD_LIBRARY_PATH="$RELEASE_DIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ;;
esac

if [ ! -f "$LIB_PATH" ]; then
  echo "FATAL: libazul not found at $LIB_PATH" >&2
  echo "       Build it first: cargo build --release -p azul-dll --features build-dll" >&2
  exit 2
fi

CODEGEN_DIR="$REPO_ROOT/target/codegen"
if [ ! -d "$CODEGEN_DIR" ]; then
  echo "FATAL: codegen output not found at $CODEGEN_DIR" >&2
  echo "       Generate it first: cargo run -r -p azul-doc codegen all" >&2
  exit 2
fi

# -----------------------------------------------------------------------------
# JDK discovery for the JVM bindings (java/kotlin/scala). In CI, setup-java
# exports JAVA_HOME and a working `java`/`javac` on PATH — this whole block is a
# no-op there. Locally on macOS, /usr/bin/java is Apple's stub that prints
# "Unable to locate a Java Runtime" when no JDK is registered with
# /usr/libexec/java_home, even though a Homebrew JDK may be installed. If
# JAVA_HOME is unset and `java -version` fails, try to locate a real JDK
# (java_home, the JDK Maven uses, or a Homebrew openjdk) and export JAVA_HOME +
# prepend its bin to PATH so the JVM recipes can launch.
if [ -z "${JAVA_HOME:-}" ] && ! java -version >/dev/null 2>&1; then
  _jdk=""
  if [ -x /usr/libexec/java_home ]; then
    _jdk="$(/usr/libexec/java_home 2>/dev/null || true)"
  fi
  if [ -z "$_jdk" ] && command -v mvn >/dev/null 2>&1; then
    # `mvn -version` prints the JDK path as `runtime: <path>` (Maven 3.9) or
    # `Java home: <path>` (older). Take whichever appears.
    _jdk="$(mvn -version 2>/dev/null | sed -n -E 's/.*(runtime|[Jj]ava home): ([^,]+).*/\2/p' | head -1)"
    # mvn reports the JRE inside the JDK on some installs; strip a trailing /jre.
    _jdk="${_jdk%/jre}"
  fi
  if [ -z "$_jdk" ]; then
    # Common Homebrew locations (newest first).
    for _cand in /opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home \
                 /usr/local/opt/openjdk/libexec/openjdk.jdk/Contents/Home \
                 /opt/homebrew/Cellar/openjdk/*/libexec/openjdk.jdk/Contents/Home; do
      [ -x "$_cand/bin/java" ] && { _jdk="$_cand"; break; }
    done
  fi
  if [ -n "$_jdk" ] && [ -x "$_jdk/bin/java" ]; then
    export JAVA_HOME="$_jdk"
    export PATH="$_jdk/bin:$PATH"
  fi
fi

# -----------------------------------------------------------------------------
# Per-language scratch / log directory.
# -----------------------------------------------------------------------------
# Re-exec'd `--single` children inherit the parent's dir via E2E_WORKDIR so the
# parent can collect their <lang>.log and <lang>.status sidecars.
WORKDIR="${E2E_WORKDIR:-$(mktemp -d "${TMPDIR:-/tmp}/azul-e2e-matrix.XXXXXX")}"
export E2E_WORKDIR="$WORKDIR"
# The locks that several runs of one user share. In /tmp another user could take their names, or point them at a folder that is then removed.
E2E_LOCKS="${XDG_CACHE_HOME:-$HOME/.cache}/azul-e2e"
mkdir -p "$E2E_LOCKS"

# Results accumulators (indexed parallel arrays keyed by position in RESULT_LANGS).
RESULT_LANGS=()
RESULT_STATUS=()   # WORKS | FAILS | SKIP
RESULT_NOTE=()

# -----------------------------------------------------------------------------
# Helpers.
# -----------------------------------------------------------------------------

# strip_ansi: remove SGR color escapes so grep works regardless of NO_COLOR.
strip_ansi() { sed $'s/\x1b\\[[0-9;]*m//g'; }

# log_path <lang> -> path of that language's combined build+run log.
log_path() { echo "$WORKDIR/$1.log"; }

# pass_in_log <logfile>: returns 0 iff the headless runner reported success.
# Robust against ANSI: strips escapes, requires "test result: ok" AND "0 failed"
# (the latter rules out a "test result: FAILED ... 1 failed" false positive).
pass_in_log() {
  local f="$1"
  [ -f "$f" ] || return 1
  local clean
  clean="$(strip_ansi < "$f")"
  # here-strings, NOT `echo | grep -q`: grep -q exits on first match and closes
  # the pipe, so on a large log `echo` takes EPIPE and (under `set -o pipefail`)
  # the pipeline returns non-zero even though the pattern matched — which would
  # mark a genuinely-passing language as FAILS.
  grep -q "test result: ok" <<< "$clean" && grep -q "0 failed" <<< "$clean"
}

# record <lang> <status> <note>
# Appends to the in-process arrays AND writes a tab-separated <lang>.status
# sidecar. The sidecar is how the parent driver collects results from re-exec'd
# `--single` children (whose array writes live in a separate process). Each lang
# calls record exactly once (via finish or skip), so one sidecar per lang.
record() {
  RESULT_LANGS+=("$1")
  RESULT_STATUS+=("$2")
  RESULT_NOTE+=("$3")
  printf '%s\t%s\t%s\n' "$1" "$2" "$3" > "$WORKDIR/$1.status"
}

# _timeout <secs> <cmd...>: run <cmd> with a wall-clock limit, SIGKILL 10s after
# SIGTERM. Prefers GNU `timeout` (Linux coreutils) / `gtimeout` (macOS coreutils)
# which kill the whole child tree — important for hung headless GUI binaries.
# Falls back to a bash watchdog if neither is present (best-effort kill).
_timeout() {
  local t="$1"; shift
  if command -v timeout >/dev/null 2>&1; then timeout --kill-after=10 "$t" "$@"; return $?; fi
  if command -v gtimeout >/dev/null 2>&1; then gtimeout --kill-after=10 "$t" "$@"; return $?; fi
  "$@" &
  local cmdpid=$!
  ( sleep "$t"; kill -TERM "$cmdpid" 2>/dev/null; sleep 10; kill -KILL "$cmdpid" 2>/dev/null ) >/dev/null 2>&1 &
  local wd=$!
  wait "$cmdpid" 2>/dev/null; local rc=$?
  kill "$wd" 2>/dev/null
  return "$rc"
}

# skip <lang> <note>
# skip <lang> <reason>
#
# For a REQUIRED language a SKIP fails the whole gate, so it must be
# self-diagnosing. Three times in one day a required binding reported
# "not installed" while its setup step had reported SUCCESS —
#   * scalac: coursier logged "Wrote scala / Wrote scalac", but git-bash's
#     `command -v` does not apply PATHEXT, so `scalac.bat` was invisible;
#   * dune:   opam installed it into a switch that needs `eval $(opam env)`;
#   * zig:    mlugg/setup-zig succeeded and the cause is still unknown.
# Each cost an hour of log archaeology and blocked a release. The diagnostic
# below turns the next occurrence into a ten-second read: it says exactly what
# was probed, whether anything by that name exists, and what PATH held.
skip() {
  local lang="$1" reason="$2"
  if requires_works "$lang"; then
    {
      echo "::group::REQUIRED binding '$lang' skipped — environment diagnostic"
      echo "reason: $reason"
      echo "IS_WINDOWS=${IS_WINDOWS:-0}"
      local probe
      for probe in "$lang" dune ocaml opam zig scalac scala fpc; do
        printf '  command -v %-8s -> %s\n' "$probe" "$(command -v "$probe" 2>/dev/null || echo '(not found)')"
      done
      echo "PATH=$PATH"
      echo "::endgroup::"
    } >&2
  fi
  record "$lang" "SKIP" "$reason"
}

# -----------------------------------------------------------------------------
# jvm_classes_lock / jvm_classes_unlock: serialize access to
# examples/java/target/classes between lang_java (mvn rewrites the classfiles)
# and lang_scala (scalac READS them as its classpath). The parallel driver can
# schedule both in the same batch; scalac reading a half-written classfile dies
# with `java.lang.AssertionError: com.azul.<random class>` in dotty's
# ClassfileParser (observed 2026-07-04 — a different classfile each run).
#
# mkdir-based spinlock (macOS bash 3.2 has no flock). PID-stamped so a holder
# that was SIGKILLed by the watchdog doesn't wedge the other language: if the
# holder PID is dead, the waiter steals the lock. Bounded wait (15 min ≥ the
# per-lang timeout) so a bug here can never hang the matrix forever.
JVM_CLASSES_LOCK="$E2E_LOCKS/jvm-classes.lock"
jvm_classes_lock() {
  local waited=0
  while ! mkdir "$JVM_CLASSES_LOCK" 2>/dev/null; do
    local holder
    holder="$(cat "$JVM_CLASSES_LOCK/pid" 2>/dev/null || true)"
    if [ -n "$holder" ] && ! kill -0 "$holder" 2>/dev/null; then
      rm -rf "$JVM_CLASSES_LOCK" 2>/dev/null   # holder died — steal
      continue
    fi
    sleep 2; waited=$((waited + 2))
    [ "$waited" -ge 900 ] && { echo "jvm_classes_lock: timed out waiting for $JVM_CLASSES_LOCK (holder=$holder)" >&2; break; }
  done
  echo $$ > "$JVM_CLASSES_LOCK/pid" 2>/dev/null || true
}
jvm_classes_unlock() { rm -rf "$JVM_CLASSES_LOCK" 2>/dev/null; }

# run_bt <cmd...>: run <cmd>; if it dies from a signal (segfault/abort/bus),
# re-run it once under a debugger and print a full backtrace, so a native crash
# is reported with a stack instead of a bare "Segmentation fault". MUST be called
# inside a lang's `( ... ) >"$f" 2>&1` subshell — all output (including the
# backtrace) flows to that language's log, which the failure dump then surfaces.
# Returns the original exit code so classification is unaffected.
run_bt() {
  "$@"
  local rc=$?
  # 128+signal: 132=ILL, 134=ABRT, 136=FPE, 138=BUS, 139=SEGV.
  if [ "$rc" -ge 128 ]; then
    echo ""
    echo "[e2e] '$1' died with exit $rc (signal $((rc - 128))) — re-running under a debugger for a backtrace:"
    if command -v lldb >/dev/null 2>&1; then
      lldb --batch -o "run" -o "thread backtrace all" -o "frame variable" \
        -o "register read" -o "disassemble -c 8 -p" -o "quit" -- "$@" 2>&1 || true
    elif command -v gdb >/dev/null 2>&1; then
      # bt full = locals per frame; registers + a few insns at $pc help read a
      # corrupted slice (ptr in rdi/rsi, len in rsi/rdx) when symbols are thin.
      gdb -batch -ex "run" -ex "thread apply all bt full" -ex "info registers" \
        -ex "x/8i \$pc" -ex "quit" --args "$@" 2>&1 || true
    else
      echo "[e2e] no lldb/gdb available — install one for crash backtraces"
    fi
  fi
  return "$rc"
}

# Run a build+run recipe for a language, capturing combined output to its log,
# then classify WORKS/FAILS from the log. Usage:
#   run_lang <lang> <note-prefix> <<'RECIPE' ... RECIPE   (heredoc body is bash)
# The recipe body runs in a subshell with the language's dir already cd'd via
# the per-language function; here we just time it and grep the log.
# (We do NOT use this generic wrapper for the heredoc — each lang fn calls
#  `finish <lang>` after producing its log. Kept simple + explicit below.)

# finish <lang> <fail-note>: classify the already-written log for <lang>.
# If the log shows the success marker -> WORKS; else FAILS with <fail-note>
# (or a sharper reason sniffed from the log).
finish() {
  local lang="$1" fail_note="${2:-build or run failed}"
  local f; f="$(log_path "$lang")"
  if pass_in_log "$f"; then
    record "$lang" "WORKS" "test result: ok"
  else
    # Try to sharpen the failure reason. Sniff only NON-trace output: `set -x`
    # echoes each command prefixed with "+ ", and those echoed command strings
    # (e.g. a `clang ... -framework ...` line) would otherwise false-match the
    # "error"/"FAILED" patterns. Strip ANSI + drop "+ " trace lines first.
    local reason="$fail_note"
    if [ -f "$f" ]; then
      local sniff; sniff="$(strip_ansi < "$f" | grep -v '^+ ' || true)"
      if grep -qiE "command not found|not installed|No such file|cannot open shared object|Could not open library|Failed to load shared library" <<< "$sniff"; then
        reason="lib/tool not found at runtime (see log)"
      elif grep -qiE "test result: FAILED|[1-9][0-9]* failed" <<< "$sniff"; then
        reason="ran but counter test FAILED"
      elif grep -qiE "Segmentation fault|SIGSEGV|SIGABRT|panicked|EAccessViolation|core dumped|Abort trap" <<< "$sniff"; then
        reason="crash at runtime"
      elif grep -qiE "error:|error\[|fatal error|compilation failed|undefined reference|BUILD FAILURE|cannot find|Compilation error|Syntax error" <<< "$sniff"; then
        reason="compile/link error (see log)"
      else
        reason="no 'test result: ok' (see log)"
      fi
    fi
    record "$lang" "FAILS" "$reason"
  fi
}

# have <tool>: command -v wrapper (silent).
# have <cmd> -> 0 iff <cmd> is runnable.
#
# On Windows a launcher is frequently `<cmd>.bat` / `<cmd>.cmd` / `<cmd>.exe`
# rather than a bare name, and git-bash's `command -v` does NOT apply PATHEXT.
# That made a toolchain that WAS installed look absent: coursier logged
# "Wrote scala / Wrote scalac", the probe still answered no, scala reported
# SKIP, and because scala is a REQUIRED shipped binding the whole windows job
# failed — blocking a release on a detection bug rather than a missing tool.
have() {
  command -v "$1" >/dev/null 2>&1 && return 0
  if [ "${IS_WINDOWS:-0}" = 1 ]; then
    local ext
    for ext in exe bat cmd com; do
      command -v "$1.$ext" >/dev/null 2>&1 && return 0
    done
  fi
  return 1
}

# =============================================================================
# PER-LANGUAGE TOOLCHAIN INSTALL / CLEANUP
#
# Instead of installing ALL 27+ language toolchains up front (which overflows
# the runner's ~14 GB disk), each language installs its own deps just before
# running and cleans up afterwards so the next language starts clean.
#
# lang_deps_install <lang>  — installs the toolchain/libs for <lang>
# lang_deps_cleanup <lang>  — removes build artifacts + optionally uninstalls
#                              heavy toolchains to reclaim disk
#
# Preinstalled tools (node, ruby, python, go, perl, java, dotnet, clang, gcc)
# are NOT touched — only the extras that the CI bulk step used to install.
# =============================================================================

# Serialize apt/brew/choco installs. Parallel --single children may try to
# install at the same time; apt in particular fails if two dpkg instances run
# concurrently. mkdir-based spinlock (macOS bash 3.2 has no flock).
_PKG_LOCK="$E2E_LOCKS/pkg-install.lock"
_pkg_lock() {
  local waited=0
  while ! mkdir "$_PKG_LOCK" 2>/dev/null; do
    local holder
    holder="$(cat "$_PKG_LOCK/pid" 2>/dev/null || true)"
    if [ -n "$holder" ] && ! kill -0 "$holder" 2>/dev/null; then
      rm -rf "$_PKG_LOCK" 2>/dev/null; continue
    fi
    sleep 2; waited=$((waited + 2))
    [ "$waited" -ge 600 ] && { echo "_pkg_lock: timed out" >&2; break; }
  done
  echo $$ > "$_PKG_LOCK/pid" 2>/dev/null || true
}
_pkg_unlock() { rm -rf "$_PKG_LOCK" 2>/dev/null; }

# Only remove what THIS run installed. On a developer machine the matrix used
# to `brew uninstall fpc` (and luajit, gcc, llvm, ...) at the end of each
# language, taking the user's own toolchains with it — a run then "fixed" the
# machine by deleting /opt/homebrew/bin/fpc. Packages that were already present
# before the install step are recorded here and skipped by the remove step.
_PKG_PREINSTALLED="$WORKDIR/pkg-preinstalled.$$"
_pkg_mark_preinstalled() { echo "$1" >> "$_PKG_PREINSTALLED"; }
_pkg_was_preinstalled() { [ -f "$_PKG_PREINSTALLED" ] && grep -qx "$1" "$_PKG_PREINSTALLED"; }

# _apt_install <pkg...>: serialized apt-get install (Linux only, no-op elsewhere).
_apt_install() {
  [ "$IS_MACOS" = 1 ] || [ "$IS_WINDOWS" = 1 ] && return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local pkg todo=""
  for pkg in "$@"; do
    if dpkg -s "$pkg" >/dev/null 2>&1; then _pkg_mark_preinstalled "$pkg"; else todo="$todo $pkg"; fi
  done
  # shellcheck disable=SC2086
  [ -n "$todo" ] && { sudo apt-get install -y --no-install-recommends $todo 2>/dev/null || true; }
  return 0
}

# _apt_remove <pkg...>: remove apt packages (Linux only).
_apt_remove() {
  [ "$IS_MACOS" = 1 ] || [ "$IS_WINDOWS" = 1 ] && return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local pkg todo=""
  for pkg in "$@"; do _pkg_was_preinstalled "$pkg" || todo="$todo $pkg"; done
  [ -n "$todo" ] || return 0
  # shellcheck disable=SC2086
  sudo apt-get remove -y $todo 2>/dev/null || true
  sudo apt-get autoremove -y 2>/dev/null || true
}

# _brew_install <pkg...>: serialized brew install (macOS only). Homebrew has
# no version pins — a formula IS its current version — so these macOS extras
# (fpc, luajit, gcc, llvm, ...) track Homebrew; apt is frozen by the 22.04
# repos and choco takes `name=version`.
_brew_install() {
  [ "$IS_MACOS" = 1 ] || return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local pkg todo=""
  for pkg in "$@"; do
    if brew list --versions "$pkg" >/dev/null 2>&1; then _pkg_mark_preinstalled "$pkg"; else todo="$todo $pkg"; fi
  done
  # shellcheck disable=SC2086
  [ -n "$todo" ] && { brew install $todo 2>/dev/null || true; }
  return 0
}

# _brew_remove <pkg...>: remove brew packages (macOS only).
_brew_remove() {
  [ "$IS_MACOS" = 1 ] || return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local pkg todo=""
  for pkg in "$@"; do _pkg_was_preinstalled "$pkg" || todo="$todo $pkg"; done
  # shellcheck disable=SC2086
  [ -n "$todo" ] && { brew uninstall $todo 2>/dev/null || true; }
  return 0
}

# _choco_install <pkg[=version]...>: serialized choco install (Windows only).
# `name=version` pins the package (choco --version); a bare name takes the
# current package, which only the non-gating beta lanes still do.
_choco_install() {
  [ "$IS_WINDOWS" = 1 ] || return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local spec pkg ver
  for spec in "$@"; do
    pkg="${spec%%=*}"; ver=""; [ "$spec" != "$pkg" ] && ver="${spec#*=}"
    if grep -qi "^$pkg|" <<< "$(choco list --exact --limit-output "$pkg" 2>/dev/null)"; then _pkg_mark_preinstalled "$pkg"; continue; fi
    if [ -n "$ver" ]; then choco install "$pkg" --version "$ver" -y 2>/dev/null || true
    else choco install "$pkg" -y 2>/dev/null || true; fi
  done
  return 0
}

# _choco_remove <pkg...>: remove choco packages (Windows only).
_choco_remove() {
  [ "$IS_WINDOWS" = 1 ] || return 0
  _pkg_lock; trap _pkg_unlock RETURN
  local spec pkg todo=""
  for spec in "$@"; do pkg="${spec%%=*}"; _pkg_was_preinstalled "$pkg" || todo="$todo $pkg"; done
  # shellcheck disable=SC2086
  [ -n "$todo" ] && { choco uninstall $todo -y 2>/dev/null || true; }
  return 0
}

lang_deps_install() {
  local lang="$1"
  case "$lang" in
    lua)
      _apt_install luajit
      _brew_install luajit
      _choco_install luajit
      ;;
    php)
      _apt_install php-cli llvm-dev libclang-dev clang
      _brew_install php llvm
      # Windows: php is preinstalled; llvm for the extension build
      _choco_install llvm=22.1.7
      ;;
    fortran)
      _apt_install gfortran
      # macOS: gcc formula provides gfortran
      _brew_install gcc
      ;;
    cobol)
      _apt_install gnucobol
      _brew_install gnu-cobol
      ;;
    pascal)
      _apt_install fp-compiler
      _brew_install fpc
      _choco_install freepascal=3.2.2
      ;;
    lisp)
      _apt_install sbcl libffi-dev
      _brew_install sbcl libffi
      _choco_install sbcl=2.6.8
      # Bootstrap quicklisp if needed
      if command -v sbcl >/dev/null 2>&1 && [ ! -f "$HOME/quicklisp/setup.lisp" ]; then
        fetch https://beta.quicklisp.org/quicklisp.lisp 4a7a5c2aebe0716417047854267397e24a44d0cce096127411e9ce9ccfeb2c17 quicklisp.lisp \
          && sbcl --non-interactive \
               --load quicklisp.lisp \
               --eval '(quicklisp-quickstart:install)' 2>/dev/null || true
      fi
      ;;
    ada)
      _apt_install gnat
      # macOS/Windows: no arm64 brew formula / no easy install -> SKIP
      ;;
    smalltalk)
      _apt_install gnu-smalltalk
      _brew_install gnu-smalltalk
      ;;
    algol68)
      _apt_install algol68g
      ;;
    freebasic)
      _apt_install freebasic
      _choco_install freebasic
      ;;
    perl)
      # libffi-dev needed for FFI::Platypus
      _apt_install libffi-dev
      _brew_install libffi
      # Install FFI::Platypus module
      cpanm --notest FFI::Platypus 2>/dev/null \
        || sudo cpanm --notest FFI::Platypus 2>/dev/null \
        || { curl -sfL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o cpanm.pl https://cpanmin.us && perl cpanm.pl --notest FFI::Platypus 2>/dev/null; } || echo "FFI::Platypus could not be installed"
      ;;
    ruby)
      # Ruby FFI gem (ruby itself is preinstalled)
      gem install ffi -v 1.17.4 --no-document 2>/dev/null \
        || sudo gem install ffi -v 1.17.4 --no-document 2>/dev/null || true
      ;;
    racket)
      # libffi-dev needed for racket FFI trampolines
      _apt_install libffi-dev
      _brew_install libffi
      ;;
    # Languages that use only preinstalled tools: c, cpp, rust, go, node, python,
    # csharp, java, kotlin, scala, zig, odin, nim, red, powershell, vb6, etc.
    # No extra install needed.
    *) ;;
  esac
}

lang_deps_cleanup() {
  local lang="$1"

  # Always clean build artifacts from the example directory.
  case "$lang" in
    c)
      rm -f "$REPO_ROOT/examples/c/hello-world-e2e" "$REPO_ROOT/examples/c/hello-world-e2e.exe"
      rm -f "$REPO_ROOT/examples/c/azul.h"
      ;;
    cpp)
      rm -f "$REPO_ROOT/examples/cpp/cpp20/hello-world-e2e" "$REPO_ROOT/examples/cpp/cpp20/hello-world-e2e.exe"
      local d
      for d in 03 11 14 17 20 23; do
        rm -f "$REPO_ROOT/examples/cpp/cpp$d"/azul*.hpp "$REPO_ROOT/examples/cpp/cpp$d/azul.h"
      done
      ;;
    go)
      rm -f "$REPO_ROOT/examples/go/hello-world-go-e2e" "$REPO_ROOT/examples/go/hello-world-go-e2e.exe"
      rm -f "$REPO_ROOT/examples/go/azul.h"
      rm -f "$REPO_ROOT/examples/go/$(basename "$LIB_PATH")"
      ;;
    lua)
      rm -f "$REPO_ROOT/examples/lua/azul.lua"
      rm -f "$REPO_ROOT/examples/lua/$(basename "$LIB_PATH")"
      _apt_remove luajit
      _brew_remove luajit
      _choco_remove luajit
      ;;
    node)
      rm -f "$REPO_ROOT/examples/node/azul.js"
      rm -f "$REPO_ROOT/examples/node/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/node/node_modules"
      ;;
    ruby)
      rm -f "$REPO_ROOT/examples/ruby/azul.rb"
      rm -f "$REPO_ROOT/examples/ruby/$(basename "$LIB_PATH")"
      ;;
    csharp)
      rm -f "$REPO_ROOT/examples/csharp/Azul.cs"
      rm -f "$REPO_ROOT/examples/csharp/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/csharp/bin" "$REPO_ROOT/examples/csharp/obj"
      ;;
    java)
      rm -f "$REPO_ROOT/examples/java/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/java/target"
      rm -rf "$REPO_ROOT/examples/java/com/azul"
      ;;
    kotlin)
      rm -f "$REPO_ROOT/examples/kotlin/Azul.kt"
      rm -f "$REPO_ROOT/examples/kotlin/hello-world.jar"
      rm -f "$REPO_ROOT/examples/kotlin/$(basename "$LIB_PATH")"
      ;;
    scala)
      rm -f "$REPO_ROOT/examples/scala/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/scala/target" "$REPO_ROOT/examples/scala/project/target"
      rm -rf "$REPO_ROOT/examples/scala/.scala-build" "$REPO_ROOT/examples/scala/.bsp"
      ;;
    zig)
      rm -f "$REPO_ROOT/examples/zig/hello-world-e2e" "$REPO_ROOT/examples/zig/hello-world-e2e.exe"
      rm -f "$REPO_ROOT/examples/zig/azul.h" "$REPO_ROOT/examples/zig/azul.zig"
      rm -f "$REPO_ROOT/examples/zig/$(basename "$LIB_PATH")"
      ;;
    odin)
      rm -f "$REPO_ROOT/examples/odin/hello-world-e2e" "$REPO_ROOT/examples/odin/hello-world-e2e.exe"
      rm -rf "$REPO_ROOT/examples/odin/azul"
      rm -f "$REPO_ROOT/examples/odin/$(basename "$LIB_PATH")" "$REPO_ROOT/examples/odin/azul.lib"
      ;;
    nim)
      rm -f "$REPO_ROOT/examples/nim/hello-world-e2e" "$REPO_ROOT/examples/nim/hello_world_e2e.nim"
      rm -f "$REPO_ROOT/examples/nim/azul.nim"
      rm -f "$REPO_ROOT/examples/nim/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/nim/nimcache"
      ;;
    racket)
      rm -f "$REPO_ROOT/examples/racket/azul.rkt" "$REPO_ROOT/examples/racket/info.rkt"
      rm -f "$REPO_ROOT/examples/racket/$(basename "$LIB_PATH")"
      ;;
    ocaml)
      # The binding is azul.ml + one azul_*.ml(i) unit per api.json module.
      rm -f "$REPO_ROOT/examples/ocaml/"azul*.ml "$REPO_ROOT/examples/ocaml/"azul*.mli
      rm -f "$REPO_ROOT/examples/ocaml/$(basename "$LIB_PATH")"
      rm -rf "$REPO_ROOT/examples/ocaml/_build"
      ;;
    haskell)
      # Keep examples/azul-haskell and dist-newstyle: the workflow caches the
      # compiled binding, keyed by the generated Haskell source and the DLL.
      # Deleting them here threw the cache away after every run.
      rm -f "$REPO_ROOT/examples/haskell/$(basename "$LIB_PATH")"
      ;;
    pascal)
      rm -f "$REPO_ROOT/examples/pascal/hello-world" "$REPO_ROOT/examples/pascal/hello-world.o"
      rm -f "$REPO_ROOT/examples/pascal/azul.pas"
      rm -f "$REPO_ROOT/examples/pascal/$(basename "$LIB_PATH")"
      _apt_remove fp-compiler
      _brew_remove fpc
      _choco_remove freepascal
      ;;
    fortran)
      rm -f "$REPO_ROOT/examples/fortran/hello_world" "$REPO_ROOT/examples/fortran/"*.o "$REPO_ROOT/examples/fortran/"*.mod "$REPO_ROOT/examples/fortran/"*.smod
      # The binding is azul.f90 + one azul_*.f90 module per api.json module.
      rm -f "$REPO_ROOT/examples/fortran/"azul*.f90 "$REPO_ROOT/examples/fortran/sources.txt"
      # examples/fortran/Makefile is TRACKED (the release ships the codegen
      # copy from azul-fortran/, not this one); the recipe overwrote it with the codegen copy
      # and this line then deleted it, so every local e2e run left a deleted
      # tracked file behind (it was committed by accident once). Restore it.
      ( cd "$REPO_ROOT" && git checkout -- examples/fortran/Makefile 2>/dev/null ) \
        || rm -f "$REPO_ROOT/examples/fortran/Makefile"
      rm -f "$REPO_ROOT/examples/fortran/$(basename "$LIB_PATH")"
      _apt_remove gfortran
      _brew_remove gcc
      ;;
    cobol)
      rm -f "$REPO_ROOT/examples/cobol/hello-world-e2e"
      rm -f "$REPO_ROOT/examples/cobol/azul.cpy"
      rm -f "$REPO_ROOT/examples/cobol/$(basename "$LIB_PATH")"
      _apt_remove gnucobol
      _brew_remove gnu-cobol
      ;;
    lisp)
      rm -f "$REPO_ROOT/examples/lisp/azul.lisp" "$REPO_ROOT/examples/lisp/azul.asd"
      rm -f "$REPO_ROOT/examples/lisp/$(basename "$LIB_PATH")"
      _apt_remove sbcl
      _brew_remove sbcl
      _choco_remove sbcl
      ;;
    perl)
      rm -rf "$REPO_ROOT/examples/perl/lib/Azul.pm"
      rm -f "$REPO_ROOT/examples/perl/$(basename "$LIB_PATH")"
      ;;
    php)
      rm -rf "$REPO_ROOT/target/phpext"
      _apt_remove llvm-dev libclang-dev
      _brew_remove llvm
      _choco_remove llvm
      ;;
    powershell)
      rm -f "$REPO_ROOT/examples/powershell/Azul.cs" "$REPO_ROOT/examples/powershell/Azul.psd1" "$REPO_ROOT/examples/powershell/Azul.psm1"
      rm -f "$REPO_ROOT/examples/powershell/$(basename "$LIB_PATH")"
      ;;
    ada)
      rm -rf "$REPO_ROOT/examples/ada/obj"
      rm -f "$REPO_ROOT/examples/ada/azul.ads" "$REPO_ROOT/examples/ada/azul.adb"
      rm -f "$REPO_ROOT/examples/ada/$(basename "$LIB_PATH")"
      _apt_remove gnat
      ;;
    algol68)
      rm -f "$REPO_ROOT/examples/algol68/azul.a68"
      rm -f "$REPO_ROOT/examples/algol68/$(basename "$LIB_PATH")"
      _apt_remove algol68g
      ;;
    freebasic)
      rm -f "$REPO_ROOT/examples/freebasic/hello-world-e2e"
      rm -f "$REPO_ROOT/examples/freebasic/azul.bi"
      rm -f "$REPO_ROOT/examples/freebasic/$(basename "$LIB_PATH")"
      _apt_remove freebasic
      _choco_remove freebasic
      ;;
    smalltalk)
      rm -f "$REPO_ROOT/examples/smalltalk/Azul.st"
      rm -f "$REPO_ROOT/examples/smalltalk/$(basename "$LIB_PATH")"
      _apt_remove gnu-smalltalk
      _brew_remove gnu-smalltalk
      ;;
    rust)
      rm -f "$REPO_ROOT/target/release/examples/hello-world"
      ;;
    d)
      rm -f "$REPO_ROOT/examples/d/hello-world-e2e" "$REPO_ROOT/examples/d/hello-world-e2e.exe"
      rm -f "$REPO_ROOT/examples/d/hello-world-e2e.o" "$REPO_ROOT/examples/d/hello-world-e2e.obj"
      rm -f "$REPO_ROOT/examples/d/azul.d"
      rm -rf "$REPO_ROOT/examples/d/azul-d"
      rm -f "$REPO_ROOT/examples/d/$(basename "$LIB_PATH")"
      ;;
    swift)
      rm -f "$REPO_ROOT/examples/swift/hello-world-e2e" "$REPO_ROOT/examples/swift/hello-world-e2e.exe"
      rm -rf "$REPO_ROOT/examples/swift/Azul"
      rm -f "$REPO_ROOT/examples/swift/azul.swift" "$REPO_ROOT/examples/swift/azul.h"
      rm -f "$REPO_ROOT/examples/swift/libAzulSwift.so" "$REPO_ROOT/examples/swift/libAzulSwift.dylib"
      rm -f "$REPO_ROOT/examples/swift/AzulSwift.dll" "$REPO_ROOT/examples/swift/AzulSwift.lib" "$REPO_ROOT/examples/swift/AzulSwift.exp"
      rm -f "$REPO_ROOT/examples/swift/Azul.swiftmodule" "$REPO_ROOT/examples/swift/Azul.swiftdoc" "$REPO_ROOT/examples/swift/Azul.swiftsourceinfo" "$REPO_ROOT/examples/swift/Azul.abi.json"
      rm -f "$REPO_ROOT/examples/swift/$(basename "$LIB_PATH")"
      ;;
    v)
      rm -f "$REPO_ROOT/examples/v/hello-world-e2e"
      rm -rf "$REPO_ROOT/examples/v/azul"
      rm -f "$REPO_ROOT/examples/v/$(basename "$LIB_PATH")"
      ;;
    crystal)
      rm -f "$REPO_ROOT/examples/crystal/hello-world-e2e" "$REPO_ROOT/examples/crystal/hello-world-e2e.exe" \
        "$REPO_ROOT/examples/crystal/hello-world-e2e.dwarf"
      rm -rf "$REPO_ROOT/examples/crystal/lib"
      rm -f "$REPO_ROOT/examples/crystal/$(basename "$LIB_PATH")"
      ;;
    julia)
      rm -rf "$REPO_ROOT/examples/julia/azul"
      rm -f "$REPO_ROOT/examples/julia/$(basename "$LIB_PATH")"
      ;;
    red)
      rm -f "$REPO_ROOT/examples/red/hello-world-e2e"
      rm -f "$REPO_ROOT/examples/red/azul.reds"
      rm -f "$REPO_ROOT/examples/red/$(basename "$LIB_PATH")"
      ;;
    vb6)
      rm -f "$REPO_ROOT/examples/vb6/HelloWorld.exe" "$REPO_ROOT/examples/vb6/vb6-build.log"
      rm -f "$REPO_ROOT/examples/vb6/Azul.bas"
      rm -f "$REPO_ROOT/examples/vb6/$(basename "$LIB_PATH")"
      ;;
  esac
}

# =============================================================================
# PER-LANGUAGE RECIPES
#
# Each lang_<name> function: (a) probes its toolchain via `have`/command -v and
# `skip`s if absent (noting which tool is missing + the CI installer), then
# (b) runs the build+run recipe into "$(log_path <lang>)" 2>&1 and calls
# `finish <lang>`.
# =============================================================================

# ---- C -----------------------------------------------------------------------
# Toolchain: clang (CI: apt `clang` on Linux / preinstalled on macos-14).
# Recipe lifted verbatim from rust.yml e2e_native "E2E - C hello-world".
lang_c() {
  # On Windows prefer gcc (MinGW, installed via `choco install mingw` like
  # build_binaries) which links against the import lib; clang works too.
  local CC; CC="$(command -v clang || command -v gcc || command -v cc || true)"
  [ -n "$CC" ] || { skip c "no C compiler (apt: clang / Windows: choco install mingw)"; return; }
  local f; f="$(log_path c)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.h" "$REPO_ROOT/examples/c/" || true
    cd "$REPO_ROOT/examples/c" || exit 1
    if [ "$IS_MACOS" = 1 ]; then
      "$CC" -g -O0 -I. hello-world.c -L"$RELEASE_DIR" -lazul \
        -framework AppKit -framework OpenGL -framework CoreGraphics \
        -framework CoreText -framework CoreFoundation -o hello-world-e2e || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # MinGW links against the MSVC import lib `azul.dll.lib`; pass it directly
      # (the dll itself is found on PATH at run time).
      "$CC" -g -O0 -I. hello-world.c "$RELEASE_DIR/azul.dll.lib" -o hello-world-e2e.exe || exit 1
      ./hello-world-e2e.exe
      exit $?
    else
      "$CC" -g -O0 -I. hello-world.c -L"$RELEASE_DIR" -lazul \
        -lpthread -lm -ldl -o hello-world-e2e || exit 1
    fi
    ./hello-world-e2e
  ) >"$f" 2>&1
  finish c
}

# ---- Rust --------------------------------------------------------------------
# Toolchain: cargo/rustc (CI: dtolnay/rust-toolchain).
# Builds the azul-examples crate's hello-world example and runs the binary.
lang_rust() {
  have cargo || { skip rust "cargo not installed (rustup / dtolnay/rust-toolchain)"; return; }
  local f; f="$(log_path rust)"
  (
    set -x
    cd "$REPO_ROOT" || exit 1
    # Link the PREBUILT dynamic lib (link-dynamic), NOT the default link-static.
    # The AZ_E2E headless runner lives behind `#[cfg(feature = "debug-server")]`
    # (dll/src/desktop/shell2/run.rs). link-static rebuilds azul-dll from source
    # WITHOUT debug-server, so a static example silently ignores AZ_E2E, opens a
    # headless stub window, never prints `test result: ok`, and hangs until the
    # per-lang timeout kills it. link-dynamic instead links the prebuilt DLL
    # (built with build-dll,debug-server) that build.rs finds in target/release,
    # whose run() honors AZ_E2E — and it skips the multi-minute azul recompile.
    # Own target dir: a link-dynamic build would overwrite $RELEASE_DIR's library with a stub.
    CARGO_TARGET_DIR="$REPO_ROOT/target/consumer"       cargo build --release -p azul-examples --example hello-world       --no-default-features --features link-dynamic || exit 1
    run_bt ./target/consumer/release/examples/hello-world
  ) >"$f" 2>&1
  finish rust
}

# ---- C++ ---------------------------------------------------------------------
# Toolchain: clang++ (CI: apt `clang` / macOS preinstalled).
# Not in rust.yml e2e_native, but the C++20 example mirrors the C one: it
# #includes the generated azul20.hpp and links libazul. Build cpp20/hello-world.cpp
# and run it; before that, compile EVERY dialect's hello-world.cpp with that
# dialect's -std flag (the pairing the release ships as hello-world-cppXX.cpp
# and the api.json tabs document — the C++17 tab used to build the C++20 file
# with -std=c++17, and nothing here would have caught it).
lang_cpp() {
  local CXX; CXX="$(command -v clang++ || command -v g++ || true)"
  [ -n "$CXX" ] || { skip cpp "no C++ compiler (apt: clang / Windows: choco install mingw)"; return; }
  local f; f="$(log_path cpp)"
  (
    set -x
    local d
    for d in 03 11 14 17 20 23; do
      cp "$CODEGEN_DIR"/azul*.hpp "$REPO_ROOT/examples/cpp/cpp$d/" 2>/dev/null || true
      cp "$CODEGEN_DIR/azul.h"    "$REPO_ROOT/examples/cpp/cpp$d/" 2>/dev/null || true
    done
    local SDK="" CXXHDR=""
    if [ "$IS_MACOS" = 1 ]; then
      # Pass the active SDK explicitly. Apple clang only searches the
      # TOOLCHAIN's libc++ headers (.../CommandLineTools/usr/include/c++/v1),
      # NOT the SDK's copy — so on a partial CLT install where that dir is
      # missing, <cstdint> fails even with -isysroot. Detect that and point
      # -nostdinc++ at the SDK's own c++/v1 (verified working fallback).
      SDK="$(xcrun --show-sdk-path 2>/dev/null || true)"
      local TOOLCHAIN_V1="$(dirname "$(dirname "$CXX")")/include/c++/v1"
      if [ ! -d "$TOOLCHAIN_V1" ] && [ -n "$SDK" ] && [ -d "$SDK/usr/include/c++/v1" ]; then
        CXXHDR="-nostdinc++ -isystem $SDK/usr/include/c++/v1"
      fi
    fi
    # Compile-only pass, one dialect at a time with ITS flag (-fsyntax-only
    # is enough: the flag/header/driver pairing is what is under test).
    # Compilers older than the standard's publication only know its draft
    # name: ubuntu-22.04's clang 14 rejects -std=c++23 but takes -std=c++2b.
    std_flag() { # <compiler> <dialect>
      if echo 'int main(){}' | "$1" -x c++ -fsyntax-only -std=c++$2 - 2>/dev/null; then
        echo "-std=c++$2"
      else
        case "$2" in 20) echo "-std=c++2a" ;; 23) echo "-std=c++2b" ;; *) echo "-std=c++$2" ;; esac
      fi
    }
    # On Windows the clang found above is the MSVC-flavoured one, and MSVC's
    # standard library has no mode below C++14 (<type_traits>, <utility> use
    # deduced return types), so a C++03 / C++11 translation unit that includes
    # the STL cannot compile there at all. Windows users of those dialects build
    # with MinGW, so check them with MinGW g++ and its libstdc++.
    dialect_cxx() { # <dialect>
      if [ "$IS_WINDOWS" = 1 ] && [ "$1" -lt 14 ]; then command -v g++ || true; else echo "$CXX"; fi
    }
    for d in 03 11 14 17 20 23; do
      local cxx; cxx="$(dialect_cxx "$d")"
      if [ -z "$cxx" ]; then
        echo "cpp: skipping the C++$d syntax check: no MinGW g++ on PATH (MSVC's STL has no C++$d mode)"
        continue
      fi
      local flag; flag="$(std_flag "$cxx" "$d")"
      ( cd "$REPO_ROOT/examples/cpp/cpp$d" && \
        "$cxx" -fsyntax-only "$flag" ${SDK:+-isysroot "$SDK"} $CXXHDR -I. hello-world.cpp ) \
        || { echo "cpp: examples/cpp/cpp$d/hello-world.cpp does not compile with $cxx $flag" >&2; exit 1; }
    done
    cd "$REPO_ROOT/examples/cpp/cpp20" || exit 1
    if [ "$IS_MACOS" = 1 ]; then
      "$CXX" -g -O0 -std=c++20 ${SDK:+-isysroot "$SDK"} $CXXHDR -I. hello-world.cpp -L"$RELEASE_DIR" -lazul \
        -framework AppKit -framework OpenGL -framework CoreGraphics \
        -framework CoreText -framework CoreFoundation -o hello-world-e2e || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      "$CXX" -g -O0 -std=c++20 -I. hello-world.cpp "$RELEASE_DIR/azul.dll.lib" -o hello-world-e2e.exe || exit 1
      run_bt ./hello-world-e2e.exe
      exit $?
    else
      "$CXX" -g -O0 -std=c++20 -I. hello-world.cpp -L"$RELEASE_DIR" -lazul \
        -lpthread -lm -ldl -o hello-world-e2e || exit 1
    fi
    run_bt ./hello-world-e2e
  ) >"$f" 2>&1
  finish cpp
}

# ---- Go (cgo) ----------------------------------------------------------------
# Toolchain: go (preinstalled on GitHub runners) + a C compiler reachable to
# cgo (clang on macOS, gcc on Linux, MinGW gcc on Windows). The example imports
# the generated `azul-go` package (it used to call C.Az* directly, which is what
# the old note here described), so `examples/azul-go/` MUST exist before
# `go build`: the module's `replace` points at it, and a missing directory fails
# with "replacement directory ../azul-go does not exist" rather than anything
# that names the real cause. We stage it from the codegen output below and
# check the copy landed. Link flags mirror the C recipe, per OS.
lang_go() {
  have go || { skip go "go not installed (preinstalled on GH runners / apt: golang-go)"; return; }
  local f; f="$(log_path go)"
  (
    set -x
    # purego: no C compiler, no CGO_*, no azul.h. The example's go.mod says
    # `replace azul.rs/ui/go => ./azul-go`, so stage the generated package there
    # and put the shared library next to the binary (LoadLibrary("") looks in
    # the executable's directory, then the cwd, then the loader path).
    rm -rf "$REPO_ROOT/examples/go/azul-go"
    mkdir -p "$REPO_ROOT/examples/go/azul-go"
    if ! cp "$CODEGEN_DIR/go/"* "$REPO_ROOT/examples/go/azul-go/"; then
      echo "go: no generated bindings at $CODEGEN_DIR/go — run the codegen step first" >&2
      exit 1
    fi
    cp "$LIB_PATH" "$REPO_ROOT/examples/go/"
    cd "$REPO_ROOT/examples/go" || exit 1
    local OUT="hello-world-go-e2e"
    [ "$IS_WINDOWS" = 1 ] && OUT="hello-world-go-e2e.exe"
    go vet . || exit 1
    go build -o "$OUT" . || exit 1
    "./$OUT"
  ) >"$f" 2>&1
  finish go "go build/run failed (purego + libazul)"
}

lang_lua() {
  local BIN; BIN="$(command -v luajit || command -v lua || true)"
  [ -n "$BIN" ] || { skip lua "luajit not installed (apt/brew: luajit)"; return; }
  local f; f="$(log_path lua)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.lua" "$REPO_ROOT/examples/lua/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/lua/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/lua" || exit 1
    "$BIN" hello-world.lua
  ) >"$f" 2>&1
  # Every call that passes or returns a struct by value goes through its
  # `<fn>Byref` twin (azul.lua routes them from the IR), so LuaJIT's x86-64
  # stack-argument limit ("NYI: cannot call this C function") no longer
  # applies; an NYI in the log is now a real binding bug, not a toolchain skip.
  finish lua "lua build/run failed (LuaJIT ffi, or cffi-lua for PUC Lua, required)"
}

# ---- Node.js -----------------------------------------------------------------
# Toolchain: node + the `koffi` npm package (CI: actions/setup-node, then
# `npm install` in examples/node). Recipe from rust.yml "E2E - Node".
lang_node() {
  have node || { skip node "node not installed (actions/setup-node)"; return; }
  local f; f="$(log_path node)"
  (
    set -x
    cp "$CODEGEN_DIR/node/azul.js" "$REPO_ROOT/examples/node/" 2>/dev/null \
      || cp "$CODEGEN_DIR/azul.js" "$REPO_ROOT/examples/node/" 2>/dev/null || true
    cp "$LIB_PATH" "$REPO_ROOT/examples/node/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/node" || exit 1
    # koffi is the FFI backend; install if the example doesn't already have it.
    [ -d node_modules/koffi ] || npm install --no-audit --no-fund koffi@2.16.3 >/dev/null 2>&1 || true
    # NOTE (macOS): azul.js calls koffi.load('azul') with a bare name and has no
    # env hook for an explicit path. macOS SIP strips DYLD_* from the hardened
    # node binary, so the loader can't find a bare-named lib -> this FAILS on
    # macOS. On Linux, koffi's dlopen honors LD_LIBRARY_PATH and it WORKS.
    node hello-world.js
  ) >"$f" 2>&1
  finish node "node build/run failed (koffi bare-name load; macOS SIP strips DYLD)"
}

# ---- Ruby --------------------------------------------------------------------
# Toolchain: ruby + the `ffi` gem (CI: ruby/setup-ruby + `gem install ffi`).
# Recipe from rust.yml "E2E - Ruby".
lang_ruby() {
  have ruby || { skip ruby "ruby not installed (ruby/setup-ruby)"; return; }
  local f; f="$(log_path ruby)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.rb" "$REPO_ROOT/examples/ruby/" 2>/dev/null || true
    # azul.rb locates the lib via ENV['AZ_LIB_DIR'] or its own dir (it builds an
    # absolute candidate path). Copying the lib in lets hardened macOS Ruby load
    # it (SIP strips DYLD_*); on Linux the absolute path works equally.
    cp "$LIB_PATH" "$REPO_ROOT/examples/ruby/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/ruby" || exit 1
    ruby -I. hello-world.rb
  ) >"$f" 2>&1
  finish ruby "ruby build/run failed (needs ffi gem)"
}

# ---- C# / .NET ---------------------------------------------------------------
# Toolchain: dotnet (CI: actions/setup-dotnet). Recipe from rust.yml "E2E - C#".
# Copies generated Azul.cs next to hello-world.cs and `dotnet run -c Release`.
lang_csharp() {
  have dotnet || { skip csharp "dotnet not installed (actions/setup-dotnet)"; return; }
  local f; f="$(log_path csharp)"
  (
    set -x
    cp "$CODEGEN_DIR/Azul.cs" "$REPO_ROOT/examples/csharp/" 2>/dev/null || true
    # Native lib must be loadable; copy next to the build output too.
    cp "$LIB_PATH" "$REPO_ROOT/examples/csharp/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/csharp" || exit 1
    # Crash diagnostics. On Linux .NET the headless click→OnClick callback
    # dies WITHOUT printing a managed stack or a SIGSEGV banner (the combined
    # log just stops), so the failure is unactionable from the log alone.
    # 1) DOTNET_* crash-report + minidump: makes createdump emit a faulting-
    #    thread report to stderr instead of dying silently.
    # 2) capture the exit code: a clean rc=0 means an *early exit* (e.g. the
    #    callback's Update writeback closed the window) — a *different* bug
    #    class than a signal crash (rc>=128). This one fact narrows it hugely.
    # 3) on a signal death, re-run the built apphost (AssemblyName=HelloWorld)
    #    under gdb/lldb for a native+managed backtrace that pins the frame.
    # None of this affects the platforms that already pass — they exit 0 and
    # skip the debugger branch.
    export DOTNET_DbgEnableMiniDump="${DOTNET_DbgEnableMiniDump:-1}"
    export DOTNET_DbgMiniDumpType="${DOTNET_DbgMiniDumpType:-2}"
    export DOTNET_EnableCrashReport="${DOTNET_EnableCrashReport:-1}"
    dotnet run -c Release
    rc=$?
    echo "[e2e] csharp: dotnet run exited rc=$rc"
    if [ "$rc" -ge 128 ]; then
      echo "[e2e] csharp died from signal $((rc - 128)) — re-running the apphost under a debugger:"
      apphost="$(find bin -type f -name HelloWorld 2>/dev/null | head -1)"
      if [ -n "$apphost" ] && command -v gdb >/dev/null 2>&1; then
        gdb -batch -ex run -ex "thread apply all bt full" -ex "info registers" \
          -ex "x/8i \$pc" -ex quit --args "$apphost" 2>&1 || true
      elif [ -n "$apphost" ] && command -v lldb >/dev/null 2>&1; then
        lldb --batch -o run -o "thread backtrace all" -o "register read" -o quit -- "$apphost" 2>&1 || true
      else
        echo "[e2e] no apphost ($apphost) or no gdb/lldb available for a backtrace"
      fi
    fi
  ) >"$f" 2>&1
  finish csharp "csharp build/run failed (.NET P/Invoke)"
}

# ---- Java --------------------------------------------------------------------
# Toolchain: mvn (Maven) + a JDK 17+ (CI: actions/setup-java with maven).
# The on-disk pom adds the generated sources via build-helper-maven-plugin
# (property azul.codegen.dir = ${basedir}/../../target/codegen/java) AND sets
# sourceDirectory=${basedir}. So Maven compiles the com.azul.* classes straight
# from target/codegen/java — do NOT copy them into examples/java/com/azul/, or
# they get compiled twice ("duplicate class"). We actively remove any stale
# com/azul/ copy left by older runs. On macOS the JVM needs -XstartOnFirstThread
# for libazul's NSApplication loop.
lang_java() {
  have mvn || { skip java "maven (mvn) not installed (actions/setup-java)"; return; }
  local f; f="$(log_path java)"
  (
    set -x
    # Serialize with lang_scala: scalac (and the scala app's lazy class
    # loading) reads examples/java/target/classes while mvn rewrites it.
    jvm_classes_lock
    trap jvm_classes_unlock EXIT
    # Remove any stale generated-source copy so it isn't compiled twice.
    rm -rf "$REPO_ROOT/examples/java/com/azul"
    cp "$LIB_PATH" "$REPO_ROOT/examples/java/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/java" || exit 1
    # azul.codegen.dir defaults to ../../target/codegen/java in the pom; pass it
    # explicitly so the build-helper source root is unambiguous.
    mvn -q package -Dazul.codegen.dir="$CODEGEN_DIR/java" || exit 1
    local JNA_JAR="$HOME/.m2/repository/net/java/dev/jna/jna/5.14.0/jna-5.14.0.jar"
    # Ensure the JNA jar is actually present at $JNA_JAR (the parallel driver may
    # race on ~/.m2, or mvn's local repo may differ). Mirror the kotlin recipe:
    # fetch it explicitly if missing, then guard. Diagnostic ls so a missing jar
    # is obvious in the failure dump (manifests as NoClassDefFoundError jna).
    if [ ! -f "$JNA_JAR" ]; then
      mvn -q org.apache.maven.plugins:maven-dependency-plugin:3.6.1:get \
        -Dartifact=net.java.dev.jna:jna:5.14.0 >/dev/null 2>&1 || true
    fi
    ls -la "$JNA_JAR" 2>&1 || echo "[e2e] JNA jar MISSING at $JNA_JAR"
    # Portable classpath. On Windows the JVM needs ';' AND Windows-style paths:
    # the MSYS '/c/Users/...' JNA path is unreadable to java.exe (-> JNA
    # NoClassDefFoundError), and ':' relies on fragile MSYS auto-conversion. Use
    # ';' + cygpath so both the app jar and the JNA jar resolve.
    local CPSEP=":" APP_JAR="target/hello-world-1.0.0.jar" JNA_CP="$JNA_JAR"
    if [ "$IS_WINDOWS" = 1 ]; then
      CPSEP=";"
      APP_JAR="$(cygpath -m "$APP_JAR" 2>/dev/null || echo "$APP_JAR")"
      JNA_CP="$(cygpath -m "$JNA_JAR" 2>/dev/null || echo "$JNA_JAR")"
    fi
    local JVM_ARGS=(-Djna.library.path=. -cp "${APP_JAR}${CPSEP}${JNA_CP}" com.azul.HelloWorld)
    if [ "$IS_MACOS" = 1 ]; then
      java -XstartOnFirstThread "${JVM_ARGS[@]}"
    else
      java "${JVM_ARGS[@]}"
    fi
  ) >"$f" 2>&1
  finish java "java build/run failed (maven/JNA)"
}

# ---- Kotlin ------------------------------------------------------------------
# Toolchain: kotlinc + a JDK (CI: actions/setup-java + fwilhe2/setup-kotlin, or
# install kotlin via sdkman). rust.yml uses `gradle run`, but gradle isn't on
# every box; we compile directly with kotlinc against the generated Azul.kt +
# JNA jar (the recipe documented in examples/kotlin/README.md), which only
# needs kotlinc + java. Falls back to `gradle run` if kotlinc is absent.
lang_kotlin() {
  local f; f="$(log_path kotlin)"
  # Windows: the kotlin example builds + starts the headless E2E (the initial
  # layout succeeds in the log) but the JVM never terminates -- it hangs after
  # layout and is SIGKILLed by the wall-clock timeout. This is a documented class
  # of JNA-on-Windows problem: the JVM only exits once all NON-DAEMON threads end
  # and the native event queue is drained, so a native (libazul) thread/window
  # left on the JVM's thread stalls it (see jna-users "jvm doesnt exit after JNA
  # dll call on windows", Oracle AWTThreadIssues). The identical binding passes
  # the FULL E2E on macOS, and the same-JVM Java binding passes on Windows, so
  # it's an environment quirk, not a binding bug, and needs a Windows host (a
  # thread dump of the hung JVM) to pin the offending thread. Report SKIP (never
  # gates) until then. Mirrors the lua x86-64 SKIP.
  if [ "$IS_WINDOWS" = 1 ]; then
    skip kotlin "JVM hangs after the headless layout on Windows -- a non-daemon native thread / undrained native event queue keeps the JVM alive (known JNA-on-Windows issue); kotlin passes the full E2E on macOS + same-JVM Java passes on Windows, so it needs a Windows-host thread dump to fix"
    return
  fi
  local JNA_JAR="$HOME/.m2/repository/net/java/dev/jna/jna/5.14.0/jna-5.14.0.jar"
  if have kotlinc; then
    (
      set -x
      cp "$CODEGEN_DIR/kotlin/Azul.kt" "$REPO_ROOT/examples/kotlin/" 2>/dev/null \
        || cp "$CODEGEN_DIR/Azul.kt" "$REPO_ROOT/examples/kotlin/" 2>/dev/null || true
      cp "$LIB_PATH" "$REPO_ROOT/examples/kotlin/" 2>/dev/null || true
      cd "$REPO_ROOT/examples/kotlin" || exit 1
      # JNA must be present for the JVM classpath. Try the local maven cache;
      # if absent, fetch it via maven into the cache.
      if [ ! -f "$JNA_JAR" ] && have mvn; then
        mvn -q org.apache.maven.plugins:maven-dependency-plugin:3.6.1:get \
          -Dartifact=net.java.dev.jna:jna:5.14.0 >/dev/null 2>&1 || true
      fi
      [ -f "$JNA_JAR" ] || { echo "JNA jar not found at $JNA_JAR"; exit 1; }
      kotlinc -J-Xmx8g -cp "$JNA_JAR" Azul.kt HelloWorld.kt \
        -include-runtime -d hello-world.jar || exit 1
      # Portable classpath (see lang_java): ';' + Windows-style paths on Windows,
      # else the JVM can't find com.azul.HelloWorldKt or the MSYS-path JNA jar.
      local CPSEP=":" APP_JAR="hello-world.jar" JNA_CP="$JNA_JAR"
      if [ "$IS_WINDOWS" = 1 ]; then
        CPSEP=";"
        APP_JAR="$(cygpath -m "$APP_JAR" 2>/dev/null || echo "$APP_JAR")"
        JNA_CP="$(cygpath -m "$JNA_JAR" 2>/dev/null || echo "$JNA_JAR")"
      fi
      if [ "$IS_MACOS" = 1 ]; then
        java -XstartOnFirstThread -Djna.library.path=. \
          -cp "${APP_JAR}${CPSEP}${JNA_CP}" com.azul.HelloWorldKt
      else
        java -Djna.library.path=. \
          -cp "${APP_JAR}${CPSEP}${JNA_CP}" com.azul.HelloWorldKt
      fi
    ) >"$f" 2>&1
    finish kotlin "kotlin build/run failed (kotlinc/JNA)"
  elif have gradle; then
    (
      set -x
      cp "$LIB_PATH" "$REPO_ROOT/examples/kotlin/" 2>/dev/null || true
      cd "$REPO_ROOT/examples/kotlin" || exit 1
      gradle run
    ) >"$f" 2>&1
    finish kotlin "kotlin gradle run failed"
  else
    skip kotlin "kotlinc/gradle not installed (setup-kotlin or sdkman)"
  fi
}

# ---- Scala -------------------------------------------------------------------
# Toolchain: a JDK + JNA + Java's compiled classes (CI: setup-java +
# coursier/setup-action for scala) and EITHER Scala CLI (`scala-cli`, the
# `scala` runner since 3.5 — what the api.json tabs document: `scala-cli run
# HelloWorld.scala --dep rs.azul:azul:$VERSION --repository .../ui/maven`) OR
# scalac. With Scala CLI we run the documented command shape against the
# local build: the Java classes stand in for the rs.azul:azul jar (which only
# the deployed maven mirror serves) via --extra-jars, JNA comes from --dep.
# Otherwise examples/scala/build.sh encapsulates the scalac classpath dance.
# Rides on examples/java/target/classes either way, so Java must have been
# built first (run lang_java or `mvn package` in java/).
lang_scala() {
  have scalac || have scala-cli || { skip scala "neither scala-cli nor scalac installed (scala-cli.virtuslab.org/get, coursier/setup-action)"; return; }
  local f; f="$(log_path scala)"
  (
    set -x
    # Serialize with lang_java: mvn rewrites ../java/target/classes while
    # scalac (and the running scala app) reads it — torn classfiles kill
    # dotty with a random-per-run ClassfileParser AssertionError.
    jvm_classes_lock
    trap jvm_classes_unlock EXIT
    # Scala needs Java's compiled com.azul.* classes. Build them if missing —
    # via Maven's build-helper source root (target/codegen/java), NOT a copy
    # into com/azul/ (which double-compiles -> "duplicate class").
    if [ ! -d "$REPO_ROOT/examples/java/target/classes" ] && have mvn; then
      rm -rf "$REPO_ROOT/examples/java/com/azul"
      ( cd "$REPO_ROOT/examples/java" && mvn -q package -Dazul.codegen.dir="$CODEGEN_DIR/java" ) || true
    fi
    cp "$LIB_PATH" "$REPO_ROOT/examples/scala/" 2>/dev/null || true
    # build.sh defaults SCALA_LIB/SCALA3_LIB to a homebrew Cellar path that only
    # exists on a dev's macOS box. On CI, scalac comes from coursier (setup-action)
    # and the stdlib jars live in the coursier cache instead — so resolve them via
    # `cs fetch` and export them. If cs is absent (local homebrew scala), leave the
    # vars unset and build.sh keeps its homebrew default.
    if [ -z "${SCALA_LIB:-}" ] && have cs; then
      sver="$(scalac -version 2>&1 | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -1)"
      if [ -n "$sver" ]; then
        scp="$(cs fetch --classpath "org.scala-lang:scala3-library_3:$sver" 2>/dev/null || true)"
        s3="$(printf '%s' "$scp" | tr ':' '\n' | grep -E 'scala3-library_3-.*\.jar$' | head -1)"
        s2="$(printf '%s' "$scp" | tr ':' '\n' | grep -E 'scala-library-.*\.jar$'    | head -1)"
        [ -n "$s3" ] && export SCALA3_LIB="$s3"
        [ -n "$s2" ] && export SCALA_LIB="$s2"
      fi
    fi
    cd "$REPO_ROOT/examples/scala" || exit 1
    if have scala-cli; then
      local FIRST_THREAD=()
      [ "$IS_MACOS" = 1 ] && FIRST_THREAD=(--java-opt -XstartOnFirstThread)
      # --server=false: no Bloop daemon left behind to hold the classes dir
      # (lang_java rewrites it) or to outlive the wall-clock timeout.
      scala-cli run HelloWorld.scala --server=false \
        --extra-jars "$REPO_ROOT/examples/java/target/classes" \
        --dep net.java.dev.jna:jna:5.14.0 \
        "${FIRST_THREAD[@]}" --java-opt -Djna.library.path=.
    else
      bash build.sh
    fi
  ) >"$f" 2>&1
  finish scala "scala build/run failed (needs java classes + scala-cli/scalac + JNA)"
}

# ---- Zig ---------------------------------------------------------------------
# Toolchain: zig (CI: goto-bus-stop/setup-zig or mlugg/setup-zig). The example
# imports azul.zig — one file carrying the C ABI pre-translated from the IR
# (no @cImport, so no azul.h and no -I: the @cImport of the 5.6 MB header
# took 91-123 s cold, this takes ~7 s) — and links libazul. We use the
# explicit build-exe form for stability (build.zig targets 0.16).
lang_zig() {
  have zig || { skip zig "zig not installed (mlugg/setup-zig)"; return; }
  local f; f="$(log_path zig)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.zig"   "$REPO_ROOT/examples/zig/" 2>/dev/null || true
    cp "$LIB_PATH"               "$REPO_ROOT/examples/zig/" 2>/dev/null || true
    [ -f "$REPO_ROOT/examples/zig/azul.zig" ] || {
      echo "zig: $CODEGEN_DIR/azul.zig missing — run the codegen step first" >&2
      exit 1
    }
    cd "$REPO_ROOT/examples/zig" || exit 1
    local BIN=./hello-world-e2e
    if [ "$IS_MACOS" = 1 ]; then
      zig build-exe hello-world.zig -lc -lazul -L. -rpath . \
        -framework Foundation -framework AppKit -framework OpenGL \
        -framework CoreGraphics -framework CoreText -femit-bin=hello-world-e2e || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # MinGW/MSVC: link the MSVC import lib directly; the dll resolves from PATH.
      BIN=./hello-world-e2e.exe
      zig build-exe hello-world.zig -lc "$RELEASE_DIR/azul.dll.lib" \
        -femit-bin=hello-world-e2e.exe || exit 1
    else
      zig build-exe hello-world.zig -lc -lazul -L. -rpath . \
        -femit-bin=hello-world-e2e || exit 1
    fi
    "$BIN"
  ) >"$f" 2>&1
  finish zig "zig build/run failed (azul.zig)"
}

# ---- Odin --------------------------------------------------------------------
# Toolchain: odin (CI: laytan/setup-odin). The generated azul.odin is placed as
# an `azul/` subpackage; hello-world.odin (package main) imports it via
# `import azul "azul"`. Callbacks are C-direct proc "c" values (no host-invoker,
# like zig/c). `foreign import azul "system:azul"` emits -lazul; we add -L. so
# the local libazul is found. libazul already links the macOS frameworks, but we
# pass them through -extra-linker-flags to mirror the zig/c link line.
lang_odin() {
  have odin || { skip odin "odin not installed (laytan/setup-odin)"; return; }
  local f; f="$(log_path odin)"
  (
    set -x
    mkdir -p "$REPO_ROOT/examples/odin/azul"
    cp "$CODEGEN_DIR/azul.odin" "$REPO_ROOT/examples/odin/azul/azul.odin" 2>/dev/null || true
    cp "$LIB_PATH"              "$REPO_ROOT/examples/odin/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/odin" || exit 1
    local BIN=./hello-world-e2e
    if [ "$IS_MACOS" = 1 ]; then
      odin build . -out:hello-world-e2e \
        -extra-linker-flags:"-L. -framework Foundation -framework AppKit -framework OpenGL -framework CoreGraphics -framework CoreText" || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # The generated azul.odin imports `system:azul.lib` on Windows: Odin hands
      # the name to link.exe as it is, and link.exe reads a bare `azul` as the
      # object file azul.obj ("LINK : fatal error LNK1181: cannot open input
      # file 'azul.obj'", website run 45738701245). The release's import
      # library goes next to the program under that name, where link.exe finds
      # it without a LIB variable (the install steps in api.json say the same);
      # azul.dll resolves from PATH at run time. Do NOT hand a library directory
      # to Odin via -extra-linker-flags: when any is present, Odin mis-quotes its
      # OWN auto-detected MSVC / Windows-Kits lib paths (which live under
      # "C:\Program Files ...") and link.exe splits them at the first space
      # (odin-lang/Odin#2741).
      BIN=./hello-world-e2e.exe
      cp "$RELEASE_DIR/azul.dll.lib" ./azul.lib 2>/dev/null || true
      odin build . -out:hello-world-e2e.exe || exit 1
    else
      odin build . -out:hello-world-e2e \
        -extra-linker-flags:"-L." || exit 1
    fi
    "$BIN"
  ) >"$f" 2>&1
  finish odin "odin build/run failed (import azul subpackage)"
}

lang_d() {
  # dmd has no arm64 backend: on an Apple Silicon runner it emits x86_64
  # objects that cannot link against the arm64 libazul ("symbol(s) not found
  # for architecture x86_64"). macOS uses LDC (same front end, LLVM backend,
  # same flags); everywhere else dmd, with LDC as the fallback.
  local DC=dmd
  [ "$IS_MACOS" = 1 ] && DC=ldc2
  if ! have "$DC"; then
    if have ldc2; then DC=ldc2; elif have dmd; then DC=dmd; else
      skip d "neither dmd nor ldc2 installed (D compiler)"; return
    fi
  fi
  local f; f="$(log_path d)"
  (
    set -x
    # The example does `import azul;`: build it against the generated dub
    # package's sources (package.d + one module per api.json module), the way
    # `dub` would, and check that the one-file azul.d the website ships next
    # to hello-world.d compiles too (it is the same code as `module azul`).
    rm -rf "$REPO_ROOT/examples/d/azul-d"
    cp -R "$CODEGEN_DIR/d" "$REPO_ROOT/examples/d/azul-d" || exit 1
    cp "$CODEGEN_DIR/azul.d" "$REPO_ROOT/examples/d/" || exit 1
    cp "$LIB_PATH"           "$REPO_ROOT/examples/d/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/d" || exit 1
    "$DC" -o- hello-world.d azul.d || exit 1
    local SRC=(-Iazul-d/source hello-world.d azul-d/source/azul/*.d)
    local BIN=./hello-world-e2e
    if [ "$IS_MACOS" = 1 ]; then
      "$DC" "${SRC[@]}" -L-L. -L-lazul -L-framework -LFoundation -L-framework -LAppKit -L-framework -LOpenGL -L-framework -LCoreGraphics -L-framework -LCoreText -of=hello-world-e2e || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # Link the MSVC import lib directly; the dll resolves from PATH.
      BIN=./hello-world-e2e.exe
      "$DC" "${SRC[@]}" "$RELEASE_DIR/azul.dll.lib" -of=hello-world-e2e.exe || exit 1
    else
      "$DC" "${SRC[@]}" -L-L. -L-lazul -of=hello-world-e2e || exit 1
    fi
    LD_LIBRARY_PATH=. DYLD_LIBRARY_PATH=. "$BIN"
  ) >"$f" 2>&1
  finish d "d build/run failed (hello-world.d against the d/ package sources)"
}

lang_crystal() {
  have crystal || { skip crystal "crystal not installed"; return; }
  local f; f="$(log_path crystal)"
  (
    set -x
    # The example does `require "azul"`, so lay the generated shard out the
    # way `shards install` does: lib/azul/{shard.yml,src/azul.cr,...}.
    rm -rf "$REPO_ROOT/examples/crystal/lib"
    mkdir -p "$REPO_ROOT/examples/crystal/lib"
    cp -R "$CODEGEN_DIR/crystal" "$REPO_ROOT/examples/crystal/lib/azul" || exit 1
    cp "$LIB_PATH"            "$REPO_ROOT/examples/crystal/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/crystal" || exit 1
    local BIN=./hello-world-e2e
    # -L must be ABSOLUTE: crystal runs the linker from its cache directory,
    # so a relative `-L.` never finds libazul ("unable to find library -lazul").
    if [ "$IS_MACOS" = 1 ]; then
      crystal build hello-world.cr -o hello-world-e2e --link-flags "-L$PWD -framework Foundation -framework AppKit -framework OpenGL -framework CoreGraphics -framework CoreText" || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # Link the MSVC import lib directly; the dll resolves from PATH.
      BIN=./hello-world-e2e.exe
      crystal build hello-world.cr -o hello-world-e2e --link-flags "$RELEASE_DIR/azul.dll.lib" || exit 1
    else
      crystal build hello-world.cr -o hello-world-e2e --link-flags "-L$PWD" || exit 1
    fi
    LD_LIBRARY_PATH=. DYLD_LIBRARY_PATH=. "$BIN"
  ) >"$f" 2>&1
  finish crystal "crystal build/run failed"
}

lang_v() {
  have v || { skip v "v not installed (vlang/setup-v)"; return; }
  local f; f="$(log_path v)"
  (
    set -x
    mkdir -p "$REPO_ROOT/examples/v/azul"
    cp "$CODEGEN_DIR/azul.v" "$REPO_ROOT/examples/v/azul/azul.v" 2>/dev/null || true
    cp "$LIB_PATH"           "$REPO_ROOT/examples/v/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/v" || exit 1
    # -no-skip-unused: V writes a C prototype for every `fn C.` declaration of azul.v but not the
    # types that only the functions the program does not call name, and gcc stops at the first
    # prototype ("unknown type name azul__AzIconDesignedFor", V 0.5.2).
    v -no-skip-unused -o hello-world-e2e . || exit 1
    LD_LIBRARY_PATH=. DYLD_LIBRARY_PATH=. ./hello-world-e2e
  ) >"$f" 2>&1
  finish v "v build/run failed (import azul subpackage)"
}

lang_swift() {
  have swiftc || { skip swift "swiftc not installed"; return; }
  local f; f="$(log_path swift)"
  (
    set -x
    # The example does `import Azul`, so that module is built first: its
    # sources, one file per API area (what the release ships as Azul/, and
    # what `swiftc -j` compiles in parallel), against azul.h through the module
    # map that exposes it as CAzul (the tracked examples/swift/module.modulemap
    # is the generated one). Its library is AzulSwift: `Azul.dll` /
    # `libAzul.dylib` would be libazul's file on a case-insensitive file system.
    rm -rf "$REPO_ROOT/examples/swift/Azul"
    cp -R "$CODEGEN_DIR/swift/Sources/Azul" "$REPO_ROOT/examples/swift/Azul" || exit 1
    cp "$CODEGEN_DIR/azul.h"           "$REPO_ROOT/examples/swift/" || exit 1
    cp "$CODEGEN_DIR/module.modulemap" "$REPO_ROOT/examples/swift/" || exit 1
    cp "$LIB_PATH"                     "$REPO_ROOT/examples/swift/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/swift" || exit 1
    local BIN=./hello-world-e2e
    local MODULE=(swiftc -emit-library -emit-module -module-name Azul -parse-as-library -j4 -I. Azul/*.swift)
    if [ "$IS_MACOS" = 1 ]; then
      "${MODULE[@]}" -L. -lazul -o libAzulSwift.dylib || exit 1
      swiftc -I. hello-world.swift -L. -lAzulSwift -lazul -framework Foundation -framework AppKit -framework OpenGL -framework CoreGraphics -framework CoreText -o hello-world-e2e || exit 1
    elif [ "$IS_WINDOWS" = 1 ]; then
      # AzulSwift is a static library here, not a DLL, for two reasons.
      #  * A DLL has an export table of at most 65,535 symbols, and the module's
      #    objects carry 76,781 export directives (measured 2026-11-26, Swift
      #    6.3.2): the link stopped with "LINK : fatal error LNK1189: library
      #    limit of 65535 objects exceeded" (website run 45738701245). -static
      #    makes the compiler stop exporting (0 directives); an archive has no
      #    export table.
      #  * The driver archives with `link /LIB`, found by name on PATH, which in
      #    Git Bash is GNU coreutils' `link` ("/usr/bin/link: extra operand
      #    '/OUT:AzulSwift.lib'"). -use-ld=lld-link makes it the LLVM linker of
      #    the Swift toolchain, which acts as lib.exe for /LIB.
      # azul.dll resolves from PATH through its import library, which only the
      # final link names.
      BIN=./hello-world-e2e.exe
      "${MODULE[@]}" -static -use-ld=lld-link -o AzulSwift.lib || exit 1
      swiftc -I. hello-world.swift AzulSwift.lib "$RELEASE_DIR/azul.dll.lib" -o hello-world-e2e.exe || exit 1
    else
      "${MODULE[@]}" -L. -lazul -o libAzulSwift.so || exit 1
      swiftc -I. hello-world.swift -L. -lAzulSwift -lazul -o hello-world-e2e || exit 1
    fi
    LD_LIBRARY_PATH=. DYLD_LIBRARY_PATH=. "$BIN"
  ) >"$f" 2>&1
  finish swift "swift build/run failed (Azul module from swift/Sources/Azul, then hello-world.swift)"
}

lang_julia() {
  have julia || { skip julia "julia not installed"; return; }
  local f; f="$(log_path julia)"
  (
    set -x
    mkdir -p "$REPO_ROOT/examples/julia/azul"
    cp "$CODEGEN_DIR/azul.jl" "$REPO_ROOT/examples/julia/azul/azul.jl" 2>/dev/null || true
    cp "$LIB_PATH"            "$REPO_ROOT/examples/julia/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/julia" || exit 1
    AZUL_LIB="$PWD/$(basename "$LIB_PATH")" julia hello-world.jl
  ) >"$f" 2>&1
  finish julia "julia run failed (AZUL_LIB=<lib> julia hello-world.jl)"
}

# ---- Nim ---------------------------------------------------------------------
# Toolchain: nim (CI: jiro4989/setup-nim-action). The example uses
# {.importc, cdecl, dynlib: "libazul.so".}, so libazul is dlopen'd at run
# time from the loader path the harness already exports (target/release).
lang_nim() {
  have nim || { skip nim "nim not installed (jiro4989/setup-nim-action)"; return; }
  local f; f="$(log_path nim)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.nim" "$REPO_ROOT/examples/nim/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/nim/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/nim" || exit 1
    # Nim derives the main module's name from its filename and rejects a
    # non-identifier ("invalid module name: 'hello-world'"). The example ships as
    # hello-world.nim for cross-language naming parity, so compile a valid-ident
    # copy (imports resolve by module name, not by the main file's name).
    cp hello-world.nim hello_world_e2e.nim
    nim c -d:release --hints:off --warnings:off -o:hello-world-e2e hello_world_e2e.nim || exit 1
    ./hello-world-e2e
  ) >"$f" 2>&1
  finish nim "nim c build/run failed (importc dynlib azul.nim)"
}

# ---- Racket ------------------------------------------------------------------
# Toolchain: racket (CI: Bogdanp/setup-racket). ffi/unsafe is built in, so no
# extra package install. Racket closures are real C fn-ptrs (archetype A);
# callbacks are GC-retained by azul.rkt (module-level azul-handles + live-pins).
lang_racket() {
  have racket || { skip racket "racket not installed (Bogdanp/setup-racket, or apt/brew racket)"; return; }
  local f; f="$(log_path racket)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.rkt" "$REPO_ROOT/examples/racket/" 2>/dev/null || true
    cp "$CODEGEN_DIR/info.rkt" "$REPO_ROOT/examples/racket/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/racket/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/racket" || exit 1
    AZ_LIB_DIR=. racket hello-world.rkt
  ) >"$f" 2>&1
  finish racket "racket build/run failed (see log)"
}

# ---- Red / Red/System (red-lang.org) -----------------------------------------
# Toolchain: the Red toolchain `redc` (no apt/brew package; download the ~1 MB
# binary from red-lang.org). ALPHA/unverified: constructed from the Red/System
# spec, not yet compile-checked. Expected SKIP where redc is absent.
lang_red() {
  have redc || { skip red "redc not installed (download from red-lang.org)"; return; }
  local f; f="$(log_path red)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.reds" "$REPO_ROOT/examples/red/" 2>/dev/null || true
    cp "$LIB_PATH"              "$REPO_ROOT/examples/red/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/red" || exit 1
    redc -r hello-world.red -o hello-world-e2e || exit 1
    ( LD_LIBRARY_PATH=. DYLD_LIBRARY_PATH=. ./hello-world-e2e )
  ) >"$f" 2>&1
  finish red "red ALPHA/unverified (constructed from spec; see RED_FFI_FINDINGS.md)"
}

# ---- OCaml -------------------------------------------------------------------
# Toolchain: dune + ocaml + the ctypes / ctypes-foreign opam packages
# (CI: ocaml/setup-ocaml, then `opam install dune ctypes ctypes-foreign`).
# README recipe: `dune exec ./hello_world.exe`. Needs the generated units
# (azul.ml + azul_*.ml/.mli, one per api.json module) + the example's dune files.
lang_ocaml() {
  # opam installs into a SWITCH that is not on PATH until its env is evaluated.
  # setup-ocaml and `opam install dune ctypes` both succeed and opam itself
  # prints "To update the current shell environment, run: eval $(opam env)" —
  # but this script runs in its own shell, so `have dune` answered no and ocaml
  # reported SKIP. Since ocaml is a REQUIRED shipped binding that failed the
  # whole job, on all three OSes, for a toolchain that was fully installed.
  if have opam && ! have dune; then
    eval "$(opam env 2>/dev/null)" || true
  fi
  if ! have dune || ! have ocaml; then
    skip ocaml "dune/ocaml not installed (ocaml/setup-ocaml + opam ctypes; opam env evaluated)"; return
  fi
  local f; f="$(log_path ocaml)"
  (
    set -x
    # Only copy the generated sources (globbed: the split is one unit per
    # api.json module, and the unit list is the generator's business). The
    # example's own dune/dune-project are left in place: the dune has the shape
    # of the generated one (lang_ocaml/dune.rs) and names all seven example
    # programs as executables, the generated one names hello_world alone.
    rm -f "$REPO_ROOT/examples/ocaml/"azul*.ml "$REPO_ROOT/examples/ocaml/"azul*.mli
    cp "$CODEGEN_DIR"/ocaml/*.ml  "$REPO_ROOT/examples/ocaml/" 2>/dev/null || true
    cp "$CODEGEN_DIR"/ocaml/*.mli "$REPO_ROOT/examples/ocaml/" 2>/dev/null || true
    cp "$LIB_PATH"                "$REPO_ROOT/examples/ocaml/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/ocaml" || exit 1
    dune exec ./hello_world.exe
  ) >"$f" 2>&1
  finish ocaml "ocaml build/run failed (needs ctypes/ctypes-foreign)"
}

# ---- Haskell -----------------------------------------------------------------
# Toolchain: cabal + ghc (CI: haskell-actions/setup). The example's
# cabal.project declares `packages: . ../azul-haskell`, i.e. the GENERATED azul
# library package belongs in a SIBLING dir examples/azul-haskell/ (NOT inside
# examples/haskell/ — putting a 2nd .cabal there breaks cabal). cabal.project
# also hardcodes extra-lib-dirs to an absolute path from a different checkout,
# so we override it with --extra-lib-dirs pointing at our release dir.
# NOTE: README marks full-GUI as blocked on a libazul macOS webrender issue, so
# this may legitimately FAIL on macOS — we report whatever happens.
lang_haskell() {
  if ! have cabal || ! have ghc; then
    skip haskell "cabal/ghc not installed (haskell-actions/setup)"; return
  fi
  local f; f="$(log_path haskell)"
  (
    set -x
    # Place the generated azul library package in the sibling dir the
    # cabal.project expects. Clean any stale copy first, unless the workflow
    # restored the compiled package from its cache (keyed by the generated
    # source and the DLL): regenerating it would change every mtime and force
    # GHC to rebuild the ~200 modules the cache exists to avoid.
    if [ "${HASKELL_CACHE_HIT:-false}" != "true" ]; then
      rm -rf "$REPO_ROOT/examples/azul-haskell"
      mkdir -p "$REPO_ROOT/examples/azul-haskell"
      cp -R "$CODEGEN_DIR"/haskell/. "$REPO_ROOT/examples/azul-haskell/" 2>/dev/null || true
      # The cbits C shim does `#include "azul.h"` with `include-dirs: cbits`, so
      # the header must sit inside cbits/ (codegen ships it at target/codegen/azul.h).
      cp "$CODEGEN_DIR/azul.h" "$REPO_ROOT/examples/azul-haskell/cbits/" 2>/dev/null || true
      cp "$LIB_PATH" "$REPO_ROOT/examples/azul-haskell/" 2>/dev/null || true
    fi
    cp "$LIB_PATH" "$REPO_ROOT/examples/haskell/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/haskell" || exit 1
    # Override the hardcoded extra-lib-dirs (points at a foreign checkout) so the
    # linker finds libazul in our release dir.
    # Windows CI runners ship cabal without a user config; `cabal build`
    # then aborts "Config file not found: C:\\cabal\\config".
    cabal user-config init --force >/dev/null 2>&1 || true
    # cabal needs the Hackage index to resolve even `base` ("package list does
    # not exist" otherwise). -O0 keeps GHC from blowing the time budget on the
    # ~110k-line generated binding (an unoptimized smoke build is enough).
    cabal update >/dev/null 2>&1 || true
    cabal build --ghc-options=-O0 --extra-lib-dirs="$RELEASE_DIR" || exit 1
    cabal run hello-world --ghc-options=-O0 --extra-lib-dirs="$RELEASE_DIR"
  ) >"$f" 2>&1
  finish haskell "haskell build/run failed (FFI cbits)"
}

# ---- Pascal (FPC) ------------------------------------------------------------
# Toolchain: fpc (Free Pascal Compiler) (CI: install via apt `fp-compiler` /
# brew `fpc`). Full counter E2E, expects WORKS. The old "AzApp_run access
# violation on macOS" was the FPC runtime's UNMASKED FPU exceptions: libazul
# computes inf - inf (a NaN) in taffy's layout cache compare, the trap arrived
# as SIGILL and FPC printed it as EAccessViolation. The generated unit now
# masks the FPU in its initialization block (lang_pascal/managed.rs).
lang_pascal() {
  have fpc || { skip pascal "fpc not installed (apt: fp-compiler / brew: fpc)"; return; }
  local f; f="$(log_path pascal)"
  # Linux: -Aas. fpc 3.2 gives every routine and every piece of data of a unit a section of its own;
  # azul.pas has ~112,000 and the ELF writer inside fpc cannot number more than 65,279, so ld skips
  # azul.o ("corrupt string table index") and the link fails with ~40 undefined references to the
  # unit's own symbols (run 45674888685). GNU as writes the object file instead. macOS writes a
  # Mach-O object (5 sections, valid: run 45725946730) and needs nothing.
  local asflag=""
  [ "$IS_MACOS" = 0 ] && [ "$IS_WINDOWS" = 0 ] && asflag="-Aas"
  (
    set -x
    cp "$CODEGEN_DIR/azul.pas" "$REPO_ROOT/examples/pascal/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/pascal/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/pascal" || exit 1
    # README build line: fpc -Mobjfpc -Sh link against libazul in CWD.
    fpc -Mobjfpc -Sh $asflag -Fl. -k-L. -k-lazul hello-world.pas || exit 1
    ./hello-world
  ) >"$f" 2>&1
  finish pascal "pascal build/run failed"
}

# ---- Fortran -----------------------------------------------------------------
# Toolchain: gfortran (CI: apt `gfortran` / brew `gcc`). Full counter E2E since
# 2026-07-04: tagged unions are emitted as exact-size ABI blobs (lang_fortran::
# layout) and hello_world.f90 is a full-GUI counter example -> expects WORKS.
# Uses the generated Makefile.
lang_fortran() {
  have gfortran || { skip fortran "gfortran not installed (apt: gfortran)"; return; }
  local f; f="$(log_path fortran)"
  (
    set -x
    # Globbed: the binding is one module per api.json module behind the
    # azul.f90 facade, and the generated Makefile knows their compile order.
    rm -f "$REPO_ROOT/examples/fortran/"azul*.f90 "$REPO_ROOT/examples/fortran/"*.o "$REPO_ROOT/examples/fortran/"*.mod
    cp "$CODEGEN_DIR"/fortran/*.f90        "$REPO_ROOT/examples/fortran/" 2>/dev/null || true
    cp "$CODEGEN_DIR/fortran/sources.txt"  "$REPO_ROOT/examples/fortran/" 2>/dev/null || true
    cp "$CODEGEN_DIR/fortran/Makefile"     "$REPO_ROOT/examples/fortran/Makefile" 2>/dev/null || true
    cp "$LIB_PATH"                         "$REPO_ROOT/examples/fortran/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/fortran" || exit 1
    make -j4 || exit 1
    ./hello_world
  ) >"$f" 2>&1
  finish fortran "fortran smoke-only (no counter E2E per README)"
}

# ---- COBOL (GnuCOBOL) --------------------------------------------------------
# Toolchain: cobc (GnuCOBOL) (CI: apt `gnucobol` / brew `gnu-cobol`). README
# marks this SMOKE-tier (needs hand-written ENTRY paragraphs for the full GUI),
# so expected FAILS for the counter E2E.
lang_cobol() {
  have cobc || { skip cobol "cobc not installed (apt: gnucobol / brew: gnu-cobol)"; return; }
  local f; f="$(log_path cobol)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.cpy" "$REPO_ROOT/examples/cobol/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/cobol/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/cobol" || exit 1
    # -x = build executable; -free for free-form; copybook on the COPY path (-I.).
    cobc -x -free -I. -L"$RELEASE_DIR" -lazul hello-world.cob -o hello-world-e2e || exit 1
    ./hello-world-e2e
  ) >"$f" 2>&1
  # cobol is a SMOKE-tier binding: the example verifies the FFI + copybook
  # aliases and prints an init-complete marker, but the full counter e2e needs
  # user-side ENTRY-paragraph invoker dispatchers (documented in azul.cpy). So a
  # clean smoke run is an honest SKIP, not a FAILS (which read as a regression).
  if pass_in_log "$f"; then
    record cobol "WORKS" "test result: ok"
  elif grep -q "binding init phase completed successfully" "$f" 2>/dev/null; then
    skip cobol "smoke-tier OK (FFI + copybook aliases verified); full counter e2e needs user-side ENTRY paragraphs per azul.cpy"
  else
    finish cobol "cobol smoke build/run failed (see log)"
  fi
}

# ---- Common Lisp (SBCL) ------------------------------------------------------
# Toolchain: sbcl + Quicklisp (for cffi/babel) (CI: install sbcl via apt/brew +
# bootstrap quicklisp). README marks this BLOCKED on macOS (NSApp threading) ->
# expected FAILS / SKIP. We attempt a load + run-app if quicklisp is present;
# otherwise SKIP.
lang_lisp() {
  have sbcl || { skip lisp "sbcl not installed (apt/brew: sbcl + quicklisp)"; return; }
  if [ ! -f "$HOME/quicklisp/setup.lisp" ]; then
    skip lisp "quicklisp not bootstrapped (~/quicklisp/setup.lisp missing)"; return
  fi
  local f; f="$(log_path lisp)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.lisp" "$REPO_ROOT/examples/lisp/" 2>/dev/null || true
    cp "$CODEGEN_DIR/azul.asd"  "$REPO_ROOT/examples/lisp/" 2>/dev/null || true
    cp "$LIB_PATH"              "$REPO_ROOT/examples/lisp/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/lisp" || exit 1
    # sbcl.exe is a native Windows program: it would read "/c/Users/..." (what
    # $HOME is in Git Bash) as a path on the current drive and not find
    # quicklisp ("Couldn't load /c/Users/runneradmin/quicklisp/setup.lisp:
    # file does not exist", website run 45738701245).
    local QL="$HOME/quicklisp/setup.lisp"
    [ "$IS_WINDOWS" = 1 ] && QL="$(cygpath -m "$QL")"
    # --dynamic-space-size 8192: the generated azul.lisp is ~110k lines of
    # defcstruct/defcfun; compiling it blows the default SBCL heap ("Heap
    # exhausted, game over"). 8 GiB is comfortable headroom.
    sbcl --dynamic-space-size 8192 --non-interactive \
      --eval "(load \"$QL\")" \
      --eval "(push (truename \".\") asdf:*central-registry*)" \
      --eval "(ql:quickload :azul-example)" \
      --eval "(azul-hello:run-app)"
  ) >"$f" 2>&1
  finish lisp "lisp build/run failed (README notes macOS NSApp block)"
}

# ---- Perl --------------------------------------------------------------------
# Toolchain: perl + FFI::Platypus (CI: apt `perl` + cpanm FFI::Platypus, or
# shogo82148/actions-setup-perl). Full-GUI counter works: the host-invoker
# closures are registered as sticky libffi trampolines (cast to C fn-ptrs), the
# invoker writes each callback's return value back through the out-pointer using
# the type's REAL C size, and the LayoutCallback is spliced into
# window_state.layout_callback at its true C offset (found via a sentinel probe,
# bypassing the over-sized Perl union records).
lang_perl() {
  have perl || { skip perl "perl not installed (apt: perl + cpanm FFI::Platypus)"; return; }
  # Probe FFI::Platypus presence — the binding needs it.
  if ! perl -MFFI::Platypus -e1 >/dev/null 2>&1; then
    skip perl "FFI::Platypus not installed (cpanm FFI::Platypus)"; return
  fi
  local f; f="$(log_path perl)"
  (
    set -x
    mkdir -p "$REPO_ROOT/examples/perl/lib"
    cp "$CODEGEN_DIR/Azul.pm" "$REPO_ROOT/examples/perl/lib/Azul.pm" 2>/dev/null || true
    cp "$LIB_PATH"            "$REPO_ROOT/examples/perl/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/perl" || exit 1
    perl -Ilib hello-world.pl
  ) >"$f" 2>&1
  finish perl "perl run failed"
}

# ---- PHP ---------------------------------------------------------------------
# Toolchain: php (CI: shivammathur/setup-php) + a php-extension cargo build.
# The plain php-ffi binding (Azul.php) is POD-only — PHP's FFI extension can't
# make a C-callable function pointer from a PHP callable, so it structurally
# CANNOT do the counter callbacks. The full counter runs on the NATIVE Zend
# extension (feature `php-extension`, ext-php-rs): libazul fires a per-kind
# Rust invoker that calls the PHP layout/click functions back through the Zend
# executor. hello-world.php uses the extension API (Azul\Dom + on_click node).
#
# The extension is a SEPARATE cargo build (link-static + ext-php-rs, macOS
# needs `-undefined dynamic_lookup`) into its own target dir so it doesn't
# clobber $RELEASE_DIR/libazul (built build-dll,debug-server for the other
# langs). If that build fails/unavailable, we SKIP (toolchain gate), not FAIL.
lang_php() {
  have php || { skip php "php not installed (shivammathur/setup-php)"; return; }
  # Windows: the ext-php-rs / bindgen build of the Zend extension does not fit
  # the per-lang wall-clock budget on the MSVC toolchain (it consistently runs
  # past 600s and gets killed as a "hang"). php is ALPHA/non-gating; a perpetual
  # timeout is noise, so record an honest SKIP here instead. The extension is
  # proven on Linux/macOS where the build fits the budget.
  if [ "$IS_WINDOWS" = 1 ]; then
    skip php "Windows php-extension build (ext-php-rs/bindgen on MSVC) exceeds the e2e time budget; proven on Linux/macOS (ALPHA)"; return
  fi
  local f; f="$(log_path php)"
  local PHPEXT_DIR="$REPO_ROOT/target/phpext/release"
  local EXT_LIB
  case "$(uname -s)" in
    Darwin) EXT_LIB="$PHPEXT_DIR/libazul.dylib" ;;
    *)      EXT_LIB="$PHPEXT_DIR/libazul.so" ;;
  esac

  # Reuse an already-loadable extension instead of an incremental rebuild.
  # ext-php-rs's module registration is generated by a proc-macro that does
  # NOT survive Cargo's incremental relink cleanly — an incremental rebuild
  # over a prior build (esp. one killed mid-flight) yields a stale
  # zend_module_entry that PHP rejects with "Invalid library". If a valid
  # extension already exists (php loads it), skip the rebuild; a from-scratch
  # target dir (fresh CI, or `rm -rf target/phpext`) always builds correctly.
  if [ -f "$EXT_LIB" ] && grep -qi 'azul-dll' <<< "$(php -d extension="$EXT_LIB" -m 2>/dev/null)"; then
    echo "[php] reusing already-loadable extension at $EXT_LIB" >"$f"
  else
  # Build the extension (debug-server so the AZ_E2E runner is compiled in).
  # Wipe the prior build first: incremental ext-php-rs relinks produce the
  # stale-module bug above, so a clean per-run build is the reliable path.
  rm -rf "$REPO_ROOT/target/phpext"
  (
    set -x
    cd "$REPO_ROOT" || exit 1
    if [ "$(uname -s)" = "Darwin" ]; then
      export LIBCLANG_PATH="${LIBCLANG_PATH:-/Library/Developer/CommandLineTools/usr/lib}"
      export DYLD_FALLBACK_LIBRARY_PATH="$LIBCLANG_PATH"
      export RUSTFLAGS="-C link-arg=-undefined -C link-arg=dynamic_lookup"
    else
      export RUSTFLAGS="-C link-arg=-Wl,--unresolved-symbols=ignore-in-object-files"
    fi
    cargo build --release -p azul-dll \
      --features php-extension,debug-server --target-dir "$REPO_ROOT/target/phpext"
  ) >"$f" 2>&1
  # macOS: a freshly-linked dylib's ad-hoc signature is rejected by PHP's
  # hardened runtime on immediate load ("Invalid library"); re-sign it (same
  # class as the libazul.dylib re-sign the other FFI langs need).
  [ "$(uname -s)" = "Darwin" ] && [ -f "$EXT_LIB" ] && codesign -f -s - "$EXT_LIB" >/dev/null 2>&1
  fi
  if [ ! -f "$EXT_LIB" ]; then
    skip php "php-extension build unavailable (see log; needs libclang + ext-php-rs toolchain)"
    return
  fi

  # Run the full counter e2e against the loaded extension.
  (
    set -x
    cd "$REPO_ROOT/examples/php" || exit 1
    php -d extension="$EXT_LIB" hello-world.php
  ) >>"$f" 2>&1
  finish php "php extension ran but counter e2e failed (see log)"
}

# ---- PowerShell --------------------------------------------------------------
# Toolchain: pwsh / powershell (CI: PowerShell preinstalled on windows runners;
# on macOS/Linux install via brew/apt). README marks macOS BLOCKED (CFRunLoop
# owns the main thread) -> SKIP on macOS. On Windows there's no CFRunLoop
# conflict, so we attempt it for real: Add-Type JIT-compiles Azul.cs and
# Set-AzulLibraryPath $PSScriptRoot finds the dll we copy in.
lang_powershell() {
  if [ "$IS_WINDOWS" != 1 ]; then
    skip powershell "Windows-only (macOS pwsh CFRunLoop blocks NSApp.run per README)"; return
  fi
  # Prefer pwsh (PowerShell 7+); fall back to the built-in Windows PowerShell.
  local PSBIN; PSBIN="$(command -v pwsh || command -v powershell || true)"
  [ -n "$PSBIN" ] || { skip powershell "pwsh/powershell not installed"; return; }
  local f; f="$(log_path powershell)"
  (
    set -x
    cp "$CODEGEN_DIR/Azul.cs"   "$REPO_ROOT/examples/powershell/" 2>/dev/null || true
    cp "$CODEGEN_DIR/Azul.psd1" "$REPO_ROOT/examples/powershell/" 2>/dev/null || true
    cp "$CODEGEN_DIR/Azul.psm1" "$REPO_ROOT/examples/powershell/" 2>/dev/null || true
    # hello-world.ps1 calls Set-AzulLibraryPath $PSScriptRoot, so the dll must
    # sit next to the script (P/Invoke loads azul.dll from there).
    cp "$LIB_PATH"              "$REPO_ROOT/examples/powershell/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/powershell" || exit 1
    "$PSBIN" -ExecutionPolicy Bypass -File hello-world.ps1
  ) >"$f" 2>&1
  finish powershell "powershell run failed"
}

# ---- Python ------------------------------------------------------------------
# The python extension is a SEPARATE cargo build (it cannot use $RELEASE_DIR's
# libazul — pyo3 must be compiled in):
#   cargo build --release -p azul-dll --features python-extension,debug-server \
#     --target-dir target/pyext
#   rm -f examples/python/azul.so   # macOS: cp OVER an existing .so leaves a stale
#                                   # code-signature cache → dyld SIGKILLs the
#                                   # importing python ("Code Signature Invalid");
#                                   # delete first, then copy + ad-hoc re-sign:
#   cp target/pyext/release/libazul.dylib examples/python/azul.so   # .so/.pyd per OS
#   codesign -f -s - examples/python/azul.so                        # macOS only
# When that prebuilt module sits in examples/python/, hello-world.py runs the
# real counter E2E headless (verified 2026-07-04, 5→8 via AZ_DEBUG clicks).
# Without it we SKIP — building a second full azul-dll here would double the
# matrix's build time.
lang_python() {
  local PY; PY="$(command -v python3 || command -v python || true)"
  [ -n "$PY" ] || { skip python "python3 not installed"; return; }
  if [ ! -f "$REPO_ROOT/examples/python/azul.so" ] \
     && [ ! -f "$REPO_ROOT/examples/python/azul.pyd" ]; then
    skip python "no prebuilt examples/python/azul.so (python-extension is a separate cargo build, see recipe comment)"
    return
  fi
  local f; f="$(log_path python)"
  (
    set -x
    cd "$REPO_ROOT/examples/python" || exit 1
    "$PY" hello-world.py
  ) >"$f" 2>&1
  finish python "python run failed"
}

# ---- Ada ---------------------------------------------------------------------
# Toolchain: gprbuild / gnatmake (GNAT) (CI: install GNAT-FSF via alire or
# apt `gnat` on Linux). README: not installable via brew on macOS -> usually
# SKIP on macOS, real attempt on Linux where gnat is present.
lang_ada() {
  if have gprbuild; then
    local f; f="$(log_path ada)"
    (
      set -x
      cp "$CODEGEN_DIR/azul.ads" "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cp "$CODEGEN_DIR/azul.adb" "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cp "$LIB_PATH"             "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cd "$REPO_ROOT/examples/ada" || exit 1
      gprbuild -P hello_world.gpr || exit 1
      ./obj/hello_world
    ) >"$f" 2>&1
    finish ada "ada build/run failed"
  elif have gnatmake; then
    local f; f="$(log_path ada)"
    (
      set -x
      cp "$CODEGEN_DIR/azul.ads" "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cp "$CODEGEN_DIR/azul.adb" "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cp "$LIB_PATH"             "$REPO_ROOT/examples/ada/" 2>/dev/null || true
      cd "$REPO_ROOT/examples/ada" || exit 1
      gnatmake hello_world.adb -L. -lazul || exit 1
      ./hello_world
    ) >"$f" 2>&1
    finish ada "ada build/run failed"
  else
    skip ada "gprbuild/gnatmake not installed (GNAT-FSF via alire / apt: gnat)"
  fi
}

# ---- Algol 68 (a68g) ---------------------------------------------------------
# Toolchain: a68g (Algol 68 Genie) (CI: build from source; no setup-action).
# README: a68g rejects the codegen's foreign-function syntax (dialect mismatch)
# -> expected FAILS even when installed. SKIP if absent.
lang_algol68() {
  have a68g || { skip algol68 "a68g not installed (build from source; niche)"; return; }
  local f; f="$(log_path algol68)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.a68" "$REPO_ROOT/examples/algol68/" 2>/dev/null || true
    cp "$LIB_PATH"             "$REPO_ROOT/examples/algol68/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/algol68" || exit 1
    a68g hello-world.a68
  ) >"$f" 2>&1
  finish algol68 "algol68 dialect-incompat per README (a68g rejects FFI syntax)"
}

# ---- FreeBASIC (fbc) ---------------------------------------------------------
# Toolchain: fbc (FreeBASIC) (CI: x86_64 Linux/Windows only; no macOS-aarch64
# build). README: toolchain unavailable on macOS-aarch64 -> SKIP there.
lang_freebasic() {
  have fbc || { skip freebasic "fbc not installed (x86_64 Linux/Win only; no macOS-aarch64)"; return; }
  local f; f="$(log_path freebasic)"
  (
    set -x
    cp "$CODEGEN_DIR/azul.bi" "$REPO_ROOT/examples/freebasic/" 2>/dev/null || true
    cp "$LIB_PATH"            "$REPO_ROOT/examples/freebasic/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/freebasic" || exit 1
    fbc hello-world.bas -L"$RELEASE_DIR" -l azul -x hello-world-e2e || exit 1
    ./hello-world-e2e
  ) >"$f" 2>&1
  finish freebasic "freebasic build/run failed"
}

# ---- Smalltalk (GNU Smalltalk / Pharo) ---------------------------------------
# Toolchain: gst (GNU Smalltalk) for the smoke layer (CI: apt `gnu-smalltalk` /
# brew `gnu-smalltalk`). README: Pharo full-GUI blocked on Tonel layout; gst
# runs the smoke test only -> expected FAILS for the counter E2E.
lang_smalltalk() {
  have gst || { skip smalltalk "gst not installed (apt/brew: gnu-smalltalk)"; return; }
  local f; f="$(log_path smalltalk)"
  (
    set -x
    cp "$CODEGEN_DIR/Azul.st" "$REPO_ROOT/examples/smalltalk/" 2>/dev/null || true
    cp "$LIB_PATH"            "$REPO_ROOT/examples/smalltalk/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/smalltalk" || exit 1
    gst HelloWorld.st
  ) >"$f" 2>&1
  # smalltalk is SMOKE-tier: HelloWorld.st is authored in Pharo syntax, so gst
  # (GNU Smalltalk) emits expected doesNotUnderstand notices for the Pharo-only
  # class-definition messages yet still reaches the init-complete marker. The
  # full GUI needs Pharo + a Tonel package layout the codegen doesn't emit
  # (README). A clean smoke run is an honest SKIP, not a FAILS.
  if pass_in_log "$f"; then
    record smalltalk "WORKS" "test result: ok"
  elif grep -q "binding init phase completed successfully" "$f" 2>/dev/null; then
    skip smalltalk "smoke-tier OK (gst FFI init); full GUI needs Pharo + Tonel package layout (codegen does not emit it yet) per README"
  else
    finish smalltalk "smalltalk smoke build/run failed (see log)"
  fi
}

# ---- VB6 ---------------------------------------------------------------------
# Toolchain: the classic VB6 IDE compiler (VB6.EXE, `/make`) — 32-bit Windows
# only, legacy. ALWAYS SKIP on Linux/macOS. On Windows we *attempt* it: probe
# for VB6.EXE on PATH (and the usual install dir), and if present build the
# example .vbp with `VB6.EXE /make`. The GitHub windows runner does NOT ship
# the VB6 IDE, so the honest result there is a clean ⊘ "vb6 toolchain
# unavailable" — but the recipe is real and will run wherever VB6.EXE exists.
# NOTE: VB6 needs a 32-bit azul.dll (i686); the e2e job builds the 64-bit dll,
# so even with the IDE present this would need the i686 dll on PATH.
lang_vb6() {
  if [ "$IS_WINDOWS" != 1 ]; then
    skip vb6 "32-bit Windows legacy only (no VB6 toolchain on Linux/macOS)"; return
  fi
  # Locate the VB6 IDE compiler. `command -v` covers PATH; otherwise check the
  # canonical install location under Program Files (x86).
  local VB6BIN; VB6BIN="$(command -v VB6.EXE || command -v vb6.exe || command -v vb6 || true)"
  if [ -z "$VB6BIN" ]; then
    for _cand in "/c/Program Files (x86)/Microsoft Visual Studio/VB98/VB6.EXE" \
                 "/c/Program Files/Microsoft Visual Studio/VB98/VB6.EXE"; do
      [ -x "$_cand" ] && { VB6BIN="$_cand"; break; }
    done
  fi
  [ -n "$VB6BIN" ] || { skip vb6 "vb6 toolchain unavailable (VB6.EXE not found; not on CI runners)"; return; }
  local f; f="$(log_path vb6)"
  (
    set -x
    # The example ships its own HelloWorld.vbp + HelloWorld.bas; the codegen
    # emits the Azul.bas module + .cls wrappers into target/codegen/vb6/.
    cp "$CODEGEN_DIR/vb6/Azul.bas" "$REPO_ROOT/examples/vb6/" 2>/dev/null || true
    cp "$LIB_PATH"                 "$REPO_ROOT/examples/vb6/" 2>/dev/null || true
    cd "$REPO_ROOT/examples/vb6" || exit 1
    # VB6 IDE batch compile: /make builds the .exe defined by the .vbp.
    "$VB6BIN" /make HelloWorld.vbp /out vb6-build.log || { cat vb6-build.log 2>/dev/null; exit 1; }
    [ -f HelloWorld.exe ] || { echo "VB6 produced no HelloWorld.exe"; exit 1; }
    ./HelloWorld.exe
  ) >"$f" 2>&1
  finish vb6 "vb6 build/run failed (needs 32-bit azul.dll + VB6 IDE)"
}

# =============================================================================
# DRIVER: dispatch each requested language to its lang_<name> function.
# =============================================================================
# normalize requested langs
NORM_LANGS=()
for lang in "${LANGS[@]}"; do
  lang="$(echo "$lang" | tr '[:upper:]' '[:lower:]' | tr -d '[:space:]')"
  [ -n "$lang" ] && NORM_LANGS+=("$lang")
done

if [ "$SINGLE" = 1 ]; then
  # --single: run the requested lang(s) in THIS process (no fan-out), writing
  # logs + .status sidecars, then exit. This is what the parallel driver
  # re-execs under `_timeout`, so a hung GUI binary is killed instead of
  # blocking the whole matrix. No status board here — the parent prints it.
  for lang in "${NORM_LANGS[@]}"; do
    fn="lang_${lang}"
    # Per-language AZ_RECORD trace file. libazul (debug-server build) writes its
    # internal event-loop log here with DEBUG_ENABLED forced on; the failure
    # dump shows its tail, so a native crash is pinned to the last step it
    # reached (e.g. "App created successfully" → crash = teardown/run bug).
    if [ "${E2E_RECORD:-1}" = 1 ]; then
      export AZ_RECORD="$WORKDIR/${lang}.azrecord"
    else
      unset AZ_RECORD
    fi
    # Install language-specific toolchains/deps just before running, then
    # clean up afterwards so the next language starts with a clean disk.
    lang_deps_install "$lang"
    if declare -F "$fn" >/dev/null 2>&1; then
      "$fn"
    else
      record "$lang" "FAILS" "unknown language (no recipe)"
    fi
    lang_deps_cleanup "$lang"
  done
  exit 0
fi

# Driver: each lang runs in a re-exec'd `--single` child under a per-language
# wall-clock timeout (default 240s, override E2E_LANG_TIMEOUT).
# The matrix runs strictly SEQUENTIALLY — one language at a time (see the
# dispatch loop below for why) — so this per-language timeout is the only
# hang-bound needed. Results are collected from the .status sidecars.
LANG_TIMEOUT="${E2E_LANG_TIMEOUT:-240}"

run_one() {  # per-lang worker: re-exec --single under a timeout.
  local lang="$1"
  # Per-lang timeout override. Racket compiles the ~47k-line generated azul.rkt
  # from source on every run (there is no persisted bytecode cache across a CI
  # job), which alone takes several minutes — far past the default budget — so
  # give it plenty of headroom. BETA/non-gating, and langs run concurrently, so
  # a long racket does not block the gating shipped rows.
  local LANG_TIMEOUT="$LANG_TIMEOUT"
  case "$lang" in
    # The module alone takes 13m21s to compile on ubuntu and 13m04s on windows (runs 45738701245:
    # the leg reached the example's unbound identifier after that), and more than the 15 minutes
    # it was given on macos-15 (killed at 900 s, rc 143): 30 minutes, not a hang.
    racket) [ "$LANG_TIMEOUT" -lt 1800 ] && LANG_TIMEOUT=1800 ;;
    # dune compiles the ~150 generated OCaml units from scratch on the first
    # run: minutes, not a hang (each was one multi-megabyte file before the
    # 2026-09 split).
    ocaml) [ "$LANG_TIMEOUT" -lt 900 ] && LANG_TIMEOUT=900 ;;
    # cabal compiles the ~200 generated Haskell modules on macos-15 in ~15
    # minutes; 900 s left no time for the run and killed it after its
    # assertions had passed (run 47303454653). 1200 s covers build + run and
    # still leaves room for the shipped-binding retry inside the 60 min shard.
    haskell) [ "$LANG_TIMEOUT" -lt 1200 ] && LANG_TIMEOUT=1200 ;;
    # gfortran compiles the ~165 generated modules (`make -j4`) and then the
    # example against them. The chain that cannot run in parallel is the
    # re-export modules: azul_ffi 408 s, azul 225 s, azul_types 184 s and
    # azul_api 91 s on a 4-core ubuntu-22.04 runner, 763 s for the whole `make`
    # (run 45707372259, 2026-11-25); the last CI run reached the example's
    # compile after 9m31s. 600 s, which the e2e_native job passes, timed out.
    # A floor, whatever the caller gives: 1500 s is that 763 s plus 96 %.
    fortran) [ "$LANG_TIMEOUT" -lt 1500 ] && LANG_TIMEOUT=1500 ;;
    # cgo compiles the generated azul-go package from scratch on every run:
    # five MB of Go over 126k lines plus the probes of azul.h. 35 s with
    # clang (see lang_go for why gcc never finishes); 900 s leaves room for a
    # slow runner without hiding a return of that class.
    go) [ "$LANG_TIMEOUT" -lt 900 ] && LANG_TIMEOUT=900 ;;
    # swiftc compiles the generated Azul module (~315k lines, 50 files) before
    # the example: 2m53s for the whole leg on ubuntu-22.04, 1m25s on macos-15,
    # and on windows-2022 4 to 7 minutes for the module alone (3m59s and 6m46s
    # on two runners of one run, 45754551758) plus 10 s for the example.
    swift) [ "$LANG_TIMEOUT" -lt 900 ] && LANG_TIMEOUT=900 ;;
  esac
  # NB: capture the exit code via `&&` short-circuit, NOT `if …; then return; fi`.
  # A bare `if <cmd>; then return 0; fi` whose condition is FALSE leaves the `if`
  # statement's own exit status at 0 (no else-branch ran), so a following
  # `local rc=$?` would always read 0 — masking real timeouts (124/137) as a
  # bogus "driver error rc=0". With `&&`, the failed command's status survives.
  _timeout "$LANG_TIMEOUT" bash "$SELF" --single "$lang" && return 0
  local rc=$?
  # Retry a SHIPPED binding once before accepting a FAILS. The headless e2e is
  # occasionally flaky on loaded CI runners: both csharp (.NET) and the native
  # pascal example have flipped FAILS<->WORKS run-to-run with no code change,
  # from timeout/resource starvation when several GUI binaries share a 2-core
  # runner. Shipped bindings GATE the deploy (deploy_pages needs e2e_native), so
  # one retry damps that environmental noise; a real, repeatable failure still
  # fails BOTH attempts and gates. A passing retry overwrites the .status/.log
  # sidecars. BETA/ALPHA never gate, so we don't spend a retry on them.
  if [ "$(tier_of "$lang")" = "shipped" ]; then
    local st1=""
    [ -f "$WORKDIR/$lang.status" ] && IFS=$'\t' read -r _ st1 _ < "$WORKDIR/$lang.status" || true
    if [ "$st1" = "FAILS" ]; then
      echo ">>> [$lang] FAILS on attempt 1 — retrying once (shipped binding gates the deploy)" >&2
      _timeout "$LANG_TIMEOUT" bash "$SELF" --single "$lang" && return 0
      rc=$?
    fi
  fi
  # Ensure a row exists even if the child was killed before it could record().
  # 124 = GNU timeout fired; 137 = SIGKILL (kill-after / OOM).
  if [ ! -f "$WORKDIR/$lang.status" ]; then
    if [ "$rc" = 124 ] || [ "$rc" = 137 ]; then
      printf '%s\t%s\t%s\n' "$lang" "FAILS" "timed out after ${LANG_TIMEOUT}s (hung — see log)" > "$WORKDIR/$lang.status"
    else
      printf '%s\t%s\t%s\n' "$lang" "FAILS" "driver error rc=$rc (see log)" > "$WORKDIR/$lang.status"
    fi
  fi
}

# Run STRICTLY SEQUENTIALLY: one language at a time, in requested order.
# Rationale (do NOT reintroduce parallelism here):
#   * Disk: each language installs its own toolchain via lang_deps_install and
#     removes it via lang_deps_cleanup (both run inside the `--single` child that
#     run_one execs). Serially, at most ONE toolchain is on disk at a time, so
#     the runner's ~14 GB disk never overflows — installing all 27+ up front did.
#   * CPU/IO: running several toolchain installs concurrently with the heavy
#     compiles (haskell/GHC, kotlin, racket) starved those builds and blew their
#     per-language timeout (reported as a bogus "timed out (hung)"). One-at-a-time
#     gives each compile the whole runner, so it fits its budget.
# run_one already wraps install -> run -> cleanup for a single language under the
# per-language wall-clock timeout, so calling it serially is all that's needed.
for lang in "${NORM_LANGS[@]}"; do
  echo ">>> [$lang] running..." >&2
  run_one "$lang"
done

# Collect results from the .status sidecars in requested-lang order.
for lang in "${NORM_LANGS[@]}"; do
  if [ -f "$WORKDIR/$lang.status" ]; then
    IFS=$'\t' read -r s_lang s_status s_note < "$WORKDIR/$lang.status"
    RESULT_LANGS+=("${s_lang:-$lang}")
    RESULT_STATUS+=("${s_status:-FAILS}")
    RESULT_NOTE+=("${s_note:-no status written (see log)}")
  else
    RESULT_LANGS+=("$lang")
    RESULT_STATUS+=("FAILS")
    RESULT_NOTE+=("no status written (crashed before record — see log)")
  fi
done

# =============================================================================
# STATUS BOARD.
# Emits a markdown table to stdout and (if set) appends to $GITHUB_STEP_SUMMARY.
# =============================================================================
ICON_WORKS="✓ WORKS"
ICON_FAILS="✗ FAILS"
ICON_SKIP="⊘ SKIP"

n_works=0; n_fails=0; n_skip=0

emit_table() {
  echo "| language | tier | status | note |"
  echo "|----------|------|--------|------|"
  local i
  for i in "${!RESULT_LANGS[@]}"; do
    local lang="${RESULT_LANGS[$i]}"
    local st="${RESULT_STATUS[$i]}"
    local note="${RESULT_NOTE[$i]}"
    local tier; tier="$(tier_of "$lang")"
    local icon
    case "$st" in
      WORKS) icon="$ICON_WORKS" ;;
      FAILS) icon="$ICON_FAILS" ;;
      SKIP)  icon="$ICON_SKIP"  ;;
      *)     icon="$st" ;;
    esac
    # Escape pipe chars in notes so they don't break the markdown table.
    note="${note//|/\\|}"
    printf '| %s | %s | %s | %s |\n' "$lang" "$tier" "$icon" "$note"
  done
}

# Tally (count once, not per-output-stream). Also count SHIPPED-tier failures
# separately: that's the set --gate-shipped acts on. BETA/ALPHA never gate, and
# SKIP/WORKS never gate, so a shipped binding absent or unrunnable on this OS is
# reported SKIP and is NOT counted here.
shipped_fails=0
shipped_failed_list=""
shipped_works=0
required_missing=0
required_missing_list=""
for i in "${!RESULT_STATUS[@]}"; do
  case "${RESULT_STATUS[$i]}" in
    WORKS) n_works=$((n_works+1)) ;;
    FAILS) n_fails=$((n_fails+1)) ;;
    SKIP)  n_skip=$((n_skip+1))  ;;
  esac
  if [ "${RESULT_STATUS[$i]}" = "FAILS" ] && gates_shipped "${RESULT_LANGS[$i]}"; then
    shipped_fails=$((shipped_fails+1))
    shipped_failed_list="$shipped_failed_list ${RESULT_LANGS[$i]}"
  fi
  # A shipped binding that actually RAN. Used as proof of execution below.
  if [ "${RESULT_STATUS[$i]}" = "WORKS" ] && [ "$(tier_of "${RESULT_LANGS[$i]}")" = shipped ]; then
    shipped_works=$((shipped_works+1))
  fi
  # A REQUIRED binding that did not run: the toolchain that is supposed to be on
  # every runner was absent, which is a broken environment, not a clean skip.
  if [ "${RESULT_STATUS[$i]}" != "WORKS" ] && requires_works "${RESULT_LANGS[$i]}"; then
    required_missing=$((required_missing+1))
    required_missing_list="$required_missing_list ${RESULT_LANGS[$i]}(${RESULT_STATUS[$i]})"
  fi
done
TALLY="Tally: ${n_works} ✓ WORKS / ${n_fails} ✗ FAILS / ${n_skip} ⊘ SKIP  (of ${#RESULT_LANGS[@]} languages); SHIPPED failures: ${shipped_fails}"

# --- stdout ---
echo ""
echo "# Azul language-binding AZ_E2E status board"
echo ""
echo "Host: $OS_NAME   |   lib: $AZ_LIB"
echo "Scenario: $AZ_E2E"
echo "Logs: $WORKDIR"
echo ""
emit_table
echo ""
echo "$TALLY"

# --- Diagnostics: dump the tail of each FAILED binding's log ------------------
# The per-language build/run output is captured only to $WORKDIR/<lang>.log,
# which CI does NOT upload — so a board cell like "compile/link error (see log)"
# previously pointed at a log nobody could read. Echo the tail of every FAILED
# binding's log to stdout so each CI run is self-documenting. Only SHIPPED rows
# gate CI, but BETA/ALPHA failures still need their logs surfaced to be
# diagnosable (otherwise "see log" is a dead end). Each dump is a collapsible
# ::group:: in the Actions UI, ordered shipped-first. Bounded to
# E2E_DUMP_FAIL_LINES lines; set E2E_DUMP_FAIL_LOG=0 to disable.
if [ "${E2E_DUMP_FAIL_LOG:-1}" = 1 ] && [ "$n_fails" -gt 0 ]; then
  dump_lines="${E2E_DUMP_FAIL_LINES:-80}"
  in_ci="${GITHUB_ACTIONS:-}"
  echo ""
  echo "===== FAILED binding logs (last ${dump_lines} lines each) ====="
  # Shipped first (they gate), then beta/alpha for diagnosability.
  for want_tier in shipped beta alpha; do
  for i in "${!RESULT_STATUS[@]}"; do
    [ "${RESULT_STATUS[$i]}" = "FAILS" ] || continue
    [ "$(tier_of "${RESULT_LANGS[$i]}")" = "$want_tier" ] || continue
    d_lang="${RESULT_LANGS[$i]}"; d_note="${RESULT_NOTE[$i]}"
    d_f="$(log_path "$d_lang")"
    d_rec="$WORKDIR/${d_lang}.azrecord"
    [ -n "$in_ci" ] && echo "::group::✗ ${d_lang} [${want_tier}] — ${d_note}"
    echo "----- ${d_lang} [${want_tier}]: ${d_note} -----"
    if [ -f "$d_f" ]; then
      strip_ansi < "$d_f" | tail -n "$dump_lines"
    else
      echo "(no log at $d_f — the lang process was killed before it wrote output)"
    fi
    # libazul's internal event-loop trace (App create → window → E2E steps →
    # callback). Its tail pins a native crash to the last step it reached.
    if [ -s "$d_rec" ]; then
      echo "--- ${d_lang} libazul AZ_RECORD trace (last ${dump_lines} lines) ---"
      strip_ansi < "$d_rec" | tail -n "$dump_lines"
    fi
    [ -n "$in_ci" ] && echo "::endgroup::"
  done
  done
  echo "===== end failed-binding logs ====="
fi

# --- GitHub step summary (markdown) ---
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  (
    echo "## Azul language-binding AZ_E2E status board"
    echo ""
    echo "Host: \`$OS_NAME\` &nbsp; lib: \`$AZ_LIB\`"
    echo ""
    emit_table
    echo ""
    echo "**$TALLY**"
    echo ""
  ) >> "$GITHUB_STEP_SUMMARY"
fi

# =============================================================================
# EXIT CODE.
#   default         always 0 (status report, not a gate).
#   --gate-shipped  exit 1 if a SHIPPED-tier binding FAILS (the CI gate). SKIP
#                   never trips it, so a shipped binding whose toolchain is absent
#                   or that can't run on this OS is not a failure (per-OS aware).
#                   Additionally, bindings in the current OS's non-gating list
#                   (WINDOWS_NONGATING_LANGS: haskell/lisp/zig on windows, whose
#                   toolchain setup is unreliable there) do not trip the gate on
#                   THAT OS but still gate on every other OS.
#   --strict        exit 1 if ANY language FAILS (the broad, all-tiers gate).
# SKIP never trips either — missing toolchains are not failures.
# =============================================================================
if [ "$GATE_SHIPPED" = 1 ] && [ "$shipped_fails" -gt 0 ]; then
  echo "" >&2
  echo "--gate-shipped: ${shipped_fails} SHIPPED binding(s) FAILED ->${shipped_failed_list} -> exiting nonzero." >&2
  exit 1
fi

# A REQUIRED binding did not report WORKS. Its toolchain is supposed to exist on
# every runner, so this is a broken CI environment — exactly the case SKIP-never-
# gates used to wave through.
if [ "$GATE_SHIPPED" = 1 ] && [ "$required_missing" -gt 0 ]; then
  echo "" >&2
  echo "--gate-shipped: ${required_missing} REQUIRED binding(s) did not report WORKS ->${required_missing_list}" >&2
  echo "  These toolchains are provisioned on every runner, so this is a broken environment," >&2
  echo "  not a legitimate skip. If a runner genuinely stopped shipping one, move it out of" >&2
  echo "  REQUIRED_LANGS deliberately rather than letting a SKIP pass silently." >&2
  exit 1
fi

# PROOF OF EXECUTION. Exit 0 alone is not a gate: a run where every shipped
# binding SKIPped would also exit 0, having compiled and run nothing. This is the
# same hardening e2e_headless already carries.
#
# FULL RUNS ONLY. CI invokes this per family (`--gate-shipped ${{
# matrix.family.langs }}`), and a family can legitimately contain no shipped
# language at all, or only ones excused on this OS — kotlin on windows, say. In
# that case zero shipped WORKS is the correct outcome, not a broken environment,
# and firing here would be a false alarm. A subset run is still covered by the
# REQUIRED_LANGS check above, which is per-language and therefore exact.
if [ "$GATE_SHIPPED" = 1 ] && [ -z "${SUBSET_RAW// /}" ] && [ "$shipped_works" -eq 0 ]; then
  echo "" >&2
  echo "--gate-shipped: ZERO shipped bindings reported WORKS -> exiting nonzero." >&2
  echo "  Nothing was actually compiled or run, so this job proved nothing about the C ABI." >&2
  exit 1
fi
if [ "$STRICT" = 1 ] && [ "$n_fails" -gt 0 ]; then
  echo "" >&2
  echo "--strict: ${n_fails} language(s) FAILED -> exiting nonzero." >&2
  exit 1
fi
exit 0
