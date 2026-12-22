#!/usr/bin/env bash
# ci-local.sh - the gate before a commit: the checks CI would run, on what you changed (ARCH27-GATE, ARCH28 RF32,
# AR6 G9/G13). The CI is manual (the owner starts it by hand), so this is the per-commit gate: rustfmt, clippy,
# the Linux build of the node, the Workers' wasm check, the fuzz crate, the workflow lint. It installs nothing.
#
#   iso/scripts/ci-local.sh                  the files changed since HEAD (staged, unstaged, new)
#   iso/scripts/ci-local.sh --since REV      the files changed since REV (after a commit: --since HEAD~1)
#   iso/scripts/ci-local.sh --crate NAME     treat the crate as changed (azctl, azinit, azlin-proto, ...); repeatable
#   iso/scripts/ci-local.sh --tests          also `cargo test --lib` the changed crates (slow: the coordinator runs the
#                                            suites at the wave's RUN step, so lanes leave this off), the tests of
#                                            scripts/gates_ratchet.py, and the ratchet itself: the baselines of the
#                                            source gates (iso/gates/*.baseline.tsv) of the work tree against the newest
#                                            tag gates-green-<date> (the coordinator tags a green run of the suites; no tag
#                                            yet: the work tree against HEAD). A new baseline file fails unless
#                                            --allow-new-baseline names it (the commit that made it says why).
#                                            GATE_SLACK=fail is set for those tests: a baseline row above the code is a
#                                            finding that names the command that lowers it, not a note on stderr.
#                                            --tests also runs `lints.py --ratchet` (no cargo): iso/lints/baseline.tsv of the work tree
#                                            against the newest gates-green tag that holds it, else HEAD - said, with the missing tag
#   iso/scripts/ci-local.sh --allow-new-baseline PATH   the baseline file PATH (from the repository's root) is new since
#                                            the tag and may stand; repeatable
#   iso/scripts/ci-local.sh --allow-new-lints CRATE   the crate has no row in iso/lints/baseline.tsv at the reference and its
#                                            rows may be new (passed to lints.py --allow-new; refused for a crate that has rows);
#                                            repeatable
#   iso/scripts/ci-local.sh --supply-chain   also the supply-chain gates (AZ_SC_REQUIRE=1 run_all.sh; needs the tools)
#   iso/scripts/ci-local.sh --fuzz           also check the fuzz crate (it is checked when iso/fuzz changed)
#   iso/scripts/ci-local.sh --lints          also the compiler's sweep (scripts/lints.py; ARCH30-2): a SEPARATE clippy config (iso/lints,
#                                            azul/lints: read only through CLIPPY_CONF_DIR, so no `-D warnings` run sees it) counts
#                                            Path::exists / is_file / is_dir / is_symlink, the raw fs verbs of the durable gate,
#                                            UnixSecs::on, todo!, unimplemented! per crate against iso/lints/baseline.tsv, which only
#                                            falls; one clippy per crate of lints.py (iso: azlin-proto, azlin-token, azinit, azctl; the six
#                                            azul crates join when ARCH30-3C has swept them): heavy, so --crate NAME limits it (it also
#                                            names the crate as changed). GATE_SLACK=fail is set for it too: a row above the code is a
#                                            finding, so a fixed site cannot pay for a new one while its row stays
#   iso/scripts/ci-local.sh --lints --self-test   instead of the counts: plants every entry in a scratch crate (a call must fail with
#                                            the lint named, the same call under #[expect] must pass, a stale #[expect] must fail)
#
# The last lines are the RESULT block: paste it into the commit message. It names what ran AND what did not (a
# missing tool, an untouched area), because "clippy was clean" without the line it ran on is how 9f3bdea5,
# 436287d0a and 40b8b0e7 reached the tree with errors the CI line finds. Exit status 1 when a check failed;
# a check that could not run is "not run", never "ok".
#
# The clippy line is CI's (iso.yml, job check: `cargo clippy --workspace --all-targets --features azctl/dev --
# -D warnings`), here per changed crate with that crate's own `dev` feature; ci_gates_tests.rs compares the two.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
ISO="$ROOT/iso"

export AZ_KEYRING="${AZ_KEYRING:-memory}" AZLIN_KEYCHAIN="${AZLIN_KEYCHAIN:-file}" AZLIN_KEYCHAIN_PASSPHRASE="${AZLIN_KEYCHAIN_PASSPHRASE:-test}" CARGO_INCREMENTAL=0
# the lowest priority and three jobs: other builds share the machine (the lane rules)
CARGO=(nice -n 10 cargo)
JOBS=(-j 3)

since="" tests=0 supply=0 fuzz=0 lints=0 selftest=0
crates=()
lint_crates=()
allow_new=()
allow_new_lints=()
while [ $# -gt 0 ]; do
  case "$1" in
    --since) since="${2:?--since REV}"; shift ;;
    --crate) crates+=("${2:?--crate NAME}"); lint_crates+=("$2"); shift ;;
    --tests) tests=1 ;;
    --allow-new-baseline) allow_new+=("${2:?--allow-new-baseline PATH}"); shift ;;
    --allow-new-lints) allow_new_lints+=("${2:?--allow-new-lints CRATE}"); shift ;;
    --supply-chain) supply=1 ;;
    --fuzz) fuzz=1 ;;
    --lints) lints=1 ;;
    --self-test) selftest=1 ;;
    -h|--help) sed -n '2,44p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done
if [ "$selftest" = 1 ] && [ "$lints" = 0 ]; then echo "--self-test goes with --lints" >&2; exit 2; fi

# a baseline row above what the code holds is a finding in a run of the tests (X-DELTA-STRUCT-KIT-10: it is a note on
# stderr that a passing test never shows, and the headroom takes the next site of that file); the kit names the command
# that lowers the row. Locally, without --tests, it stays a note.
if [ "$tests" = 1 ]; then export GATE_SLACK="${GATE_SLACK:-fail}"; fi

ok=()
failed=()
skipped=()
step() { printf '\n== %s\n' "$*"; }
good() { ok+=("$1"); printf '[ok] %s\n' "$1"; }
bad() { failed+=("$1"); printf '[FAIL] %s\n' "$1"; }
skip() { skipped+=("$1: $2"); printf '[not run] %s: %s\n' "$1" "$2"; }
# run LABEL COMMAND...: the command, its output shown; the label is ok or FAIL
run() {
  local label="$1"; shift
  printf '$ %s\n' "$*"
  if "$@"; then good "$label"; else bad "$label"; fi
}
# within DIR LABEL COMMAND...: run in another directory and come back (no subshell: the lists above stay ours)
within() {
  local dir="$1" old="$PWD"; shift
  cd "$dir" || { bad "$1 (no directory $dir)"; return 1; }
  run "$@"
  cd "$old" || return 1
}

cd "$ROOT" || exit 2
if [ -n "$since" ]; then
  changed="$(git diff --name-only "$since" -- | sort -u)"
else
  changed="$( { git diff --name-only HEAD --; git ls-files --others --exclude-standard; } | sort -u)"
fi
# what still exists (a deleted file has nothing to format)
existing=()
while IFS= read -r f; do
  if [ -n "$f" ] && [ -e "$f" ]; then existing+=("$f"); fi
done <<EOF
$changed
EOF

# the crates of iso/ that changed: iso/crates/<name>/...
while IFS= read -r f; do
  case "$f" in iso/crates/*/*) c="${f#iso/crates/}"; crates+=("${c%%/*}") ;; esac
done <<EOF
$changed
EOF
if [ ${#crates[@]} -gt 0 ]; then
  sorted="$(printf '%s\n' "${crates[@]}" | sort -u)"
  crates=()
  while IFS= read -r c; do crates+=("$c"); done <<EOF
$sorted
EOF
fi

# touches PREFIX...: whether a changed file starts with one of them
touches() {
  local p f
  for f in "${existing[@]+"${existing[@]}"}"; do
    for p in "$@"; do
      case "$f" in "$p"*) return 0 ;; esac
    done
  done
  return 1
}
has_crate() { local c; for c in "${crates[@]+"${crates[@]}"}"; do [ "$c" = "$1" ] && return 0; done; return 1; }

printf 'ci-local: %d changed files; crates: %s\n' "${#existing[@]}" "${crates[*]:-none}"

# --- rustfmt on the changed files only (never `cargo fmt --all`: it also formats the path dependencies) -------------
step "rustfmt --check on the changed .rs files"
rs=()
for f in "${existing[@]+"${existing[@]}"}"; do
  case "$f" in
    */target/*) ;;
    *.rs) rs+=("$ROOT/$f") ;;
  esac
done
if [ ${#rs[@]} -eq 0 ]; then
  skip "rustfmt" "no .rs file changed"
elif ! command -v rustfmt >/dev/null; then
  skip "rustfmt" "rustfmt is not installed"
else
  run "rustfmt --check (${#rs[@]} files)" rustfmt --edition 2021 --check "${rs[@]}"
fi

# --- clippy per changed crate: CI's line, with that crate's own dev feature ----------------------------------------------
dev_for() { case "$1" in azctl|azinit) echo dev ;; esac; }
step "clippy --all-targets -D warnings per changed crate (CI: cargo clippy --workspace --all-targets --features azctl/dev -- -D warnings)"
if [ ${#crates[@]} -eq 0 ]; then
  skip "clippy" "no crate of iso/crates changed"
else
  for c in "${crates[@]}"; do
    f="$(dev_for "$c")"
    if [ -n "$f" ]; then
      within "$ISO" "clippy $c" "${CARGO[@]}" clippy -p "$c" --all-targets --features "$f" "${JOBS[@]}" -- -D warnings
    else
      within "$ISO" "clippy $c" "${CARGO[@]}" clippy -p "$c" --all-targets "${JOBS[@]}" -- -D warnings
    fi
  done
fi

# --- the node for Linux: init/ is cfg(target_os = "linux") and does not compile on a Mac or Windows host -------------------
step "the node for x86_64-unknown-linux-gnu (azinit; init/ compiles only there)"
if has_crate azinit || touches iso/image/; then
  if ! command -v cargo-zigbuild >/dev/null; then
    skip "zigbuild azinit x86_64-unknown-linux-gnu" "cargo-zigbuild is not installed"
  elif ! rustup target list --installed 2>/dev/null | grep -qx x86_64-unknown-linux-gnu; then
    skip "zigbuild azinit x86_64-unknown-linux-gnu" "the rust target x86_64-unknown-linux-gnu is not installed"
  else
    within "$ISO" "zigbuild check azinit x86_64-unknown-linux-gnu" "${CARGO[@]}" zigbuild check --target x86_64-unknown-linux-gnu -p azinit --features dev "${JOBS[@]}"
  fi
else
  skip "zigbuild azinit" "azinit did not change"
fi

# --- the Workers (wasm32; outside the workspace, so nothing above reaches them) ---------------------------------------------
step "the Workers (CI: iso.yml job workers - fmt, check --locked, clippy --locked -D warnings in each directory)"
workers=0
for w in token watcher; do
  if touches "iso/azworker/$w/"; then
    workers=1
    if [ ! -d "$ISO/azworker/$w" ]; then bad "worker $w (no directory)"; continue; fi
    within "$ISO/azworker/$w" "worker $w: cargo fmt -- --check" cargo fmt -- --check
    within "$ISO/azworker/$w" "worker $w: cargo check --locked" "${CARGO[@]}" check --locked "${JOBS[@]}"
    within "$ISO/azworker/$w" "worker $w: cargo clippy --locked" "${CARGO[@]}" clippy --locked "${JOBS[@]}" -- -D warnings
  fi
done
if [ "$workers" = 0 ]; then skip "workers" "iso/azworker did not change"; fi

# --- the fuzz crate (outside the workspace; `cargo fuzz run` builds only the target it is asked for) ---------------------------
step "the fuzz crate (CI: iso.yml job check - cargo check --manifest-path fuzz/Cargo.toml --bins --locked)"
if [ "$fuzz" = 1 ] || touches iso/fuzz/; then
  within "$ISO" "fuzz crate: every target" "${CARGO[@]}" check --manifest-path fuzz/Cargo.toml --bins --locked "${JOBS[@]}"
else
  skip "fuzz crate" "iso/fuzz did not change (--fuzz checks it anyway)"
fi

# --- the workflows and the manifests (python3 with PyYAML; AZ_REQUIRE=1 makes a missing module a failure) ---------------------
step "the workflow lint and the manifests nobody builds"
if touches .github/ iso/scripts/workflow_lint.py iso/scripts/manifests_built.py iso/scripts/tool-pins.toml iso/scripts/ci-requirements.txt iso/Cargo.toml Cargo.toml apps/azctl/Cargo.toml iso/fuzz/Cargo.toml iso/azworker/; then
  within "$ISO" "workflow lint (WL1-WL10)" env AZ_REQUIRE=1 python3 scripts/workflow_lint.py
  within "$ISO" "manifests_built" env AZ_REQUIRE=1 python3 scripts/manifests_built.py
else
  skip "workflow lint, manifests_built" "no workflow, manifest or lint file changed"
fi

# --- the supply-chain gates and the tests, on request ----------------------------------------------------------------------------------
if [ "$supply" = 1 ]; then
  step "the supply-chain gates (run_all.sh, every tool required)"
  within "$ISO" "supply-chain gates" env AZ_SC_REQUIRE=1 scripts/supply-chain/run_all.sh
else
  skip "supply-chain gates" "--supply-chain not given"
fi
# --- the compiler's sweep (ARCH29 section 9.4 A7 and A8, ARCH30-2): scripts/lints.py ----------------------------------------------------
# `cargo clippy --no-deps -- -A clippy::all -W clippy::disallowed_methods -W clippy::todo -W clippy::unimplemented -W
# unfulfilled_lint_expectations` per crate, with CLIPPY_CONF_DIR on iso/lints or azul/lints (a separate config: the old sites would turn
# every `-D warnings` run red). It counts with -W because a denied lint fails the lib unit and cargo then never checks the bins and
# tests behind it; the script is what denies: a count above the row of iso/lints/baseline.tsv fails, a stale #[expect] fails, and the
# end state (every site under #[expect(.., reason = "<register id>")], the entries in the real clippy.toml) is `-D` on the same line,
# which the self-test runs too. Exit 3 is "nothing failed but a crate could not run" (no azul checkout): "not run", never "ok".
step "the compiler's sweep (scripts/lints.py: stat family, raw fs verbs, UnixSecs::on, todo!, unimplemented!)"
if [ "$lints" = 1 ]; then
  within "$ISO" "lints.py's own tests" python3 -m unittest scripts/test_lints.py
  lint_args=(--jobs 3 --sites)   # every site as file:line: the report of the sweep is its sites
  lint_label="lints: the counts against iso/lints/baseline.tsv"
  if [ "$selftest" = 1 ]; then
    lint_args=(--self-test)
    lint_label="lints self-test: every entry planted, caught, excused by #[expect], a stale #[expect] refused"
  else
    for c in "${lint_crates[@]+"${lint_crates[@]}"}"; do lint_args+=(--crate "$c"); done
  fi
  printf '$ GATE_SLACK=fail python3 scripts/lints.py %s\n' "${lint_args[*]}"
  # GATE_SLACK=fail: a baseline row above the code is a finding here too (X-DELTA-STRUCT4-8), not a note a passing run never shows
  ( cd "$ISO" && GATE_SLACK="${GATE_SLACK:-fail}" python3 scripts/lints.py "${lint_args[@]}" ); lint_rc=$?
  case "$lint_rc" in
    0) good "$lint_label" ;;
    3) skip "$lint_label" "a crate or a config could not run (no azul checkout beside this repository? AZUL_DIR)" ;;
    *) bad "$lint_label" ;;
  esac
else
  skip "lints" "--lints not given (the compiler's sweep: one clippy per crate, heavy)"
fi
# the baselines of the source gates only fall (ARCH29 C3a, X-DELTA-STRUCT-KIT-2): a script nobody runs against a tag that
# does not exist stops no lane from raising a row by hand. --tests runs the script's own tests (python3, no cargo) and
# the script: the baselines of the WORK TREE (so a raise is seen before its commit) against the newest gates-green-<date>
# tag, which the coordinator makes after a green run of the suites; until the first tag exists the work tree is compared
# with HEAD, and the missing tag is said, never hidden. A new baseline file fails unless --allow-new-baseline names it.
if [ "$tests" = 1 ]; then
  step "the baselines of the source gates only fall (iso/scripts/gates_ratchet.py)"
  within "$ISO" "gates_ratchet.py's own tests" python3 -m unittest scripts/test_gates_ratchet.py
  # the patch mutants' replay (ARCH31-1, CI: iso.yml jobs check and mutants): its own tests on a fake cargo; they end with
  # "every iso/mutants/*.patch still applies to HEAD", so a refactor that moves a patch's lines is seen before its commit
  within "$ISO" "mutants.py's own tests (a fake cargo; every patch still applies to HEAD)" python3 -m unittest scripts/test_mutants.py
  allow=()
  for p in "${allow_new[@]+"${allow_new[@]}"}"; do allow+=(--allow-new "$p"); done
  green="$(git -C "$ROOT" tag -l 'gates-green-*' | sort | tail -1)"
  if [ -n "$green" ]; then
    within "$ISO" "gates_ratchet.py: the work tree against $green" python3 scripts/gates_ratchet.py "$green" --worktree "${allow[@]+"${allow[@]}"}"
  else
    skip "gates_ratchet.py against a green tag" "no gates-green-<date> tag exists yet (the coordinator tags the first green run of the suites; docs/TESTING.md, The gate kit)"
    within "$ISO" "gates_ratchet.py: the work tree against HEAD (no gates-green tag yet)" python3 scripts/gates_ratchet.py HEAD --worktree "${allow[@]+"${allow[@]}"}"
  fi
  # the compiler's sweep has its own baseline (iso/lints/baseline.tsv: crate, entry, all, prod): the same ratchet, no cargo. It reads the
  # tags itself and says which reference it used and why it was not a tag (X-DELTA-STRUCT4-8)
  within "$ISO" "lints.py's own tests (the ratchet's planted raises)" python3 -m unittest scripts/test_lints.py
  lint_allow=()
  for c in "${allow_new_lints[@]+"${allow_new_lints[@]}"}"; do lint_allow+=(--allow-new "$c"); done
  within "$ISO" "lints.py --ratchet: iso/lints/baseline.tsv of the work tree against the green tag (else HEAD)" python3 scripts/lints.py --ratchet "${lint_allow[@]+"${lint_allow[@]}"}"
else
  skip "gates_ratchet.py" "--tests not given"
fi
if [ "$tests" = 1 ] && [ ${#crates[@]} -gt 0 ]; then
  step "cargo test --lib per changed crate"
  for c in "${crates[@]}"; do
    f="$(dev_for "$c")"
    if [ -n "$f" ]; then
      within "$ISO" "test $c" "${CARGO[@]}" test -p "$c" --features "$f" --lib --no-fail-fast "${JOBS[@]}"
    else
      within "$ISO" "test $c" "${CARGO[@]}" test -p "$c" --lib --no-fail-fast "${JOBS[@]}"
    fi
  done
else
  skip "tests" "--tests not given (they run at the wave's RUN step)"
fi
if touches apps/azctl/; then
  skip "AzCtl (apps/azctl)" "the GUI links libazul: check it with AZ_LINK_PATH=<azul>/target/release/libazul.a cargo check -p AzCtl --all-targets"
fi

# --- the result block -----------------------------------------------------------------------------------------------------------------
printf '\n== ci-local result (paste it into the commit message)\n'
printf 'ci-local:\n'
for x in "${ok[@]+"${ok[@]}"}"; do printf '  ok: %s\n' "$x"; done
for x in "${failed[@]+"${failed[@]}"}"; do printf '  FAILED: %s\n' "$x"; done
for x in "${skipped[@]+"${skipped[@]}"}"; do printf '  not run: %s\n' "$x"; done
[ ${#failed[@]} -eq 0 ]
