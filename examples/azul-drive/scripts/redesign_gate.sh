#!/usr/bin/env bash
# redesign_gate.sh: AzDrive on the sidebar family, every step with its REAL exit code, on one runner (or the box).
#
#   BOX_BY=sidebar-drive python3 box.py run <ref> 'AZDRIVE_ONLY=autofix,check bash examples/azul-drive/scripts/redesign_gate.sh' \
#     --artifacts 'api.json api.diff demo-out/azdrive-shots/** demo-out/azdrive-e2e/** azdrive-check.txt azdrive-tests.txt'
#
# Steps (AZDRIVE_ONLY names them; none named = all of them, in this order):
#   autofix     api.json through azul-doc as scripts/ci/sidebar_gate.sh does it (`SIDEBAR_ONLY=autofix`): only while the committed
#               api.json lacks the types of the work (the SidebarRow's glyph and drop fields, the family of widgets)
#   check       codegen of the bindings from the api.json as it stands, then `cargo check -p azlin-drive --all-targets` (no library is linked)
#   clippy      `cargo clippy -p azlin-drive --all-targets --no-deps -- -D warnings`, the apps' lint gate (scripts/ci/sheet_gate.sh `apps_clippy`);
#               lint_summary.py prints the findings of AzDrive's own files (the count per lint first)
#   clippy_fix  (only when named) `cargo clippy --fix` over AzDrive: the patch of what clippy fixes by itself, azdrive-clippy-fix.patch
#   build       the desktop QA build of AzDrive (scripts/ci/desktop_e2e_build.sh linux AzDrive): the shipped libazul with the debug
#               server, the e2e executor and the test hooks, and the app linked against it (demo-out/apps/AzDrive-e2e-linux);
#               AZDRIVE_REUSE_RUN=<run id> takes the one an earlier run uploaded instead (rounds of scenarios or battery only)
#   tests       the tests of AzDrive's lib (all of them; AZDRIVE_TEST_FILTER narrows), linked against the libazul of the bindings (a debug build-dll)
#   scenarios   examples/azul-drive/e2e/redesign*.json (examples/azul-drive/scripts/e2e_redesign.sh), the pictures in
#               demo-out/azdrive-shots; redesign_diag*.json assert nothing and print what the windows hold
#   py          the older Python battery (scripts/azdrive_e2e.py, steps 1 to 17: file operations, layouts, sorts, panes ...) over the QA build; AZDRIVE_PY_ARGS
#               hands it switches (--skip 1,1c ...); its log and pictures are in demo-out/azdrive-py
#   widget      the widget side of this branch (the additions to layout/src/widgets/sidebar.rs): SIDEBAR's `tests` (the family's tests of azul-layout by
#               name, sidebar-tests.txt) and `clippy` (the CI's clippy line of azul-layout, -D warnings) steps of scripts/ci/sidebar_gate.sh
#   before      (only when named, and always the LAST step: it builds a second library, 25 minutes or more) the BEFORE picture: the old
#               AzDrive (the tree of $AZDRIVE_BEFORE_SHA, default master 181b930466) as a QA build in a second checkout, over the first
#               look (examples/azul-drive/scripts/first_look.sh); the new tree's first look is the `scenarios` step's, the pair is
#               demo-out/azdrive-shots/first_look_before and first_look_after. A timeout here costs only this picture
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the script is
# 0 only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${AZDRIVE_ONLY:-}"

# a runner is a shared, scarce thing: when the compile check failed, nothing that needs the compiled app can pass, and the long steps
# (the real library, the QA build) are not started (their exit code is 99)
compiled=1

run() {
  local name="$1"
  shift
  # a step that edits the checkout, or builds a second library, runs only when it is named
  if { [ "$name" = clippy_fix ] || [ "$name" = before ]; } && [ -z "$only" ]; then
    return 0
  fi
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  if [ "$compiled" -eq 0 ]; then
    case "$name" in
      tests|build|scenarios|py|before)
        echo "=== STEP $name: skipped, the check failed"
        names+=("$name")
        codes+=(99)
        return 0
        ;;
    esac
  fi
  echo "=== STEP $name: $*"
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  [ "$name" = check ] && [ "$code" -ne 0 ] && compiled=0
  echo "=== STEP $name: exit $code"
}

autofix() {
  SIDEBAR_ONLY=autofix bash scripts/ci/sidebar_gate.sh 2>&1 | tail -60
  return "${PIPESTATUS[0]}"
}
run autofix autofix

# the real libazul of the bindings as they stand (an app built over the generated bindings links it; the build script of azul-dll
# refuses `cargo check` into a target folder that holds it, so a COPY of the library is what AZ_LINK_PATH names)
LIBDIR="$PWD/demo-out/azdrive-lib"
dll() {
  cargo run -r -p azul-doc -- codegen all 2>&1 | tail -3
  cargo build -p azul-dll --features build-dll 2>&1 | tail -3
  local code=${PIPESTATUS[0]}
  mkdir -p "$LIBDIR"
  cp target/debug/libazul.so "$LIBDIR/" || code=1
  return "$code"
}
# a compile or lint pass links nothing: an empty stub libazul in a folder of its own satisfies the build script of azul-dll (it refuses a
# library inside the cargo profile directory), so the real library (a long build) is only for the tests
STUBDIR="$PWD/demo-out/azdrive-stub"
bindings() {
  cargo run -r -p azul-doc -- codegen all 2>&1 | tail -3
  mkdir -p "$STUBDIR"
  : > "$STUBDIR/libazul.so"
}
check() {
  bindings
  AZ_LINK_PATH="$STUBDIR" cargo check -p azlin-drive --all-targets --message-format json > azdrive-check.json 2> azdrive-check.txt
  local code=$?
  echo "AZDRIVE check exit $code"
  grep -E '^error' azdrive-check.txt | sort -u | head -100
  python3 examples/azul-drive/scripts/lint_summary.py azdrive-check.json | head -150
  tail -3 azdrive-check.txt
  return "$code"
}
run check check

# the apps' lint gate: -D warnings, --no-deps (the path dependencies of the app are not AzDrive's to lint), every target
clippy() {
  bindings
  AZ_LINK_PATH="$STUBDIR" cargo clippy -p azlin-drive --all-targets --no-deps --message-format json -- -D warnings > azdrive-clippy.json 2> azdrive-clippy.txt
  local code=$?
  echo "AZDRIVE clippy exit $code"
  grep -E '^error' azdrive-clippy.txt | sort -u | head -20
  python3 examples/azul-drive/scripts/lint_summary.py azdrive-clippy.json | head -400
  return "$code"
}
run clippy clippy

# the lint fixes clippy can apply by itself, as a patch to apply on the Mac (only when named: it edits the checkout)
clippy_fix() {
  bindings
  AZ_LINK_PATH="$STUBDIR" cargo clippy --fix --allow-dirty --allow-no-vcs -p azlin-drive --all-targets --no-deps \
    > azdrive-clippy-fix.txt 2>&1
  local code=$?
  git diff -- examples/azul-drive > azdrive-clippy-fix.patch
  echo "AZDRIVE clippy --fix exit $code: $(git diff --stat -- examples/azul-drive | tail -1)"
  tail -5 azdrive-clippy-fix.txt
  return 0
}
run clippy_fix clippy_fix

build() {
  # AZDRIVE_REUSE_RUN=<run id>: the QA build of an earlier run (its artifact holds demo-out/apps/AzDrive-e2e-linux), for the
  # rounds that change scenarios or the Python battery and no Rust: a minute instead of half an hour
  if [ -n "${AZDRIVE_REUSE_RUN:-}" ]; then
    mkdir -p demo-out/reuse demo-out/apps
    gh run download "$AZDRIVE_REUSE_RUN" --repo "${GITHUB_REPOSITORY:-fschutt/azul}" --name remote-Linux --dir demo-out/reuse || return 1
    cp demo-out/reuse/demo-out/apps/AzDrive-e2e-linux demo-out/apps/AzDrive-e2e-linux || return 1
    chmod +x demo-out/apps/AzDrive-e2e-linux
    return 0
  fi
  cargo run -r -p azul-doc -- codegen all 2>&1 | tail -3
  bash scripts/ci/desktop_e2e_build.sh linux AzDrive 2>&1 | tail -60
  return "${PIPESTATUS[0]}"
}
run build build

# the tests of AzDrive's lib, ALL of them (AZDRIVE_TEST_FILTER names a few, as `cargo test` takes them), over the libazul of the bindings
tests() {
  if [ ! -f "$LIBDIR/libazul.so" ]; then
    dll || return 1
  fi
  # shellcheck disable=SC2086
  AZ_LINK_PATH="$LIBDIR" \
    cargo test -p azlin-drive --lib --no-fail-fast -- ${AZDRIVE_TEST_FILTER:-} 2>&1 | tee azdrive-tests.txt | grep -v -E '^test .* \.\.\. ok$' | tail -150
  return "${PIPESTATUS[0]}"
}
run tests tests

scenarios() {
  bash examples/azul-drive/scripts/e2e_redesign.sh demo-out/apps/AzDrive-e2e-linux
  local code=$?
  # the first look of the new app: the AFTER of the pair the `before` step completes (the old app's picture)
  bash examples/azul-drive/scripts/first_look.sh demo-out/apps/AzDrive-e2e-linux demo-out/azdrive-shots/first_look_after \
    --screen home --sample --form desktop || code=1
  return "$code"
}
run scenarios scenarios

# the older battery, headless, over the same QA build (its logs stay in the folder the artifacts take)
pysuite() {
  mkdir -p demo-out/azdrive-py/tmp
  # shellcheck disable=SC2086
  TMPDIR="$PWD/demo-out/azdrive-py/tmp" AZ_BACKEND=headless python3 scripts/azdrive_e2e.py \
    --bin demo-out/apps/AzDrive-e2e-linux --out demo-out/azdrive-py/shots --keep-logs --keep-going ${AZDRIVE_PY_ARGS:-} \
    > demo-out/azdrive-py/suite.log 2>&1
  local code=$?
  tail -40 demo-out/azdrive-py/suite.log
  return "$code"
}
run py pysuite

# the widget side: the family's tests and the CI's clippy line of azul-layout (what lands on master with the additions to sidebar.rs)
widget() {
  SIDEBAR_ONLY=tests,clippy bash scripts/ci/sidebar_gate.sh 2>&1 | tail -60
  return "${PIPESTATUS[0]}"
}
run widget widget

# the BEFORE picture: the old AzDrive, built as the QA build in a second checkout (the commit is fetched by its full SHA), over the same
# first look. Last, so that a timeout costs this picture and nothing else. The old manifest does not say `e2e = true` for AzDrive: the
# checkout is edited on the runner, as this branch's manifest does (a runner is disposable; the first tree's build folder goes to make
# room for the second library)
before() {
  local sha="${AZDRIVE_BEFORE_SHA:-181b9304665842cd7400626ef240f9b3967e9c63}"
  local root="$PWD"
  local old="$root/../azdrive-before"
  mkdir -p demo-out/azdrive-before
  git fetch --quiet --depth=1 origin "$sha" || return 1
  git worktree add --detach "$old" "$sha" || return 1
  python3 - "$old/scripts/demo_apps.toml" <<'PY' || return 1
import sys
path = sys.argv[1]
out, done = [], False
for line in open(path).read().split("\n"):
    out.append(line)
    if not done and line.strip() == 'dir = "examples/azul-drive"':
        out.append("e2e = true")
        done = True
if not done:
    sys.exit("the old manifest has no AzDrive entry")
open(path, "w").write("\n".join(out))
PY
  if [ "${GITHUB_ACTIONS:-}" = true ]; then
    cargo clean 2>&1 | tail -1
  fi
  (cd "$old" && cargo run -r -p azul-doc -- codegen all 2>&1 | tail -3 && bash scripts/ci/desktop_e2e_build.sh linux AzDrive 2>&1 | tail -60) \
    | tee demo-out/azdrive-before/build.txt | tail -20
  local code=${PIPESTATUS[0]}
  [ "$code" -eq 0 ] || return "$code"
  bash examples/azul-drive/scripts/first_look.sh "$old/demo-out/apps/AzDrive-e2e-linux" demo-out/azdrive-shots/first_look_before \
    --screen home --sample
}
run before before

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: AZDRIVE_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
