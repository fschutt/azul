#!/usr/bin/env bash
# The scenario files of AzCalendar and AzMeet (AzChat) and their pictures, on a GitHub runner (the bindings must be
# generated first):
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/wp_a_frame.sh' --codegen \
#       --artifacts $'target/pictures/wp-a/*/*.png\ntarget/pictures/wp-a/*.txt\ntarget/pictures/wp-a/*.patch'
#
# One app only (the other is skipped):  bash scripts/ci/wp_a_frame.sh AzCalendar
# A fast run (no clippy, no engine tests, no unit tests, no dial call), only the scenario files whose name matches a pattern:
#   WPA_FAST=1 WPA_FILES='bar' bash scripts/ci/wp_a_frame.sh
#
# In order: clippy -D warnings over both apps (and the patch of what `clippy --fix` can do by itself), the engine files this work
# touches (the shells' tests of azul-layout and the CI's two strict clippy lines over azul-core / azul-css / azul-layout), then a
# libazul with the debug server, the E2E scripting and the test hooks (`build-dll,test-hooks`), the apps over it, the apps'
# unit tests, then every scenario file through the engine's own executor (AZ_E2E=<file>: the app runs the file and exits):
#   - examples/<app>/e2e/*_desktop.json: the desktop's 1280 x 800 window (the sidebar, the ribbon with words, the docked Preview);
#   - examples/<app>/e2e/*_sizes.json: the phone's layout at the sizes of other phones (360 x 640, an iPhone 16 Pro's display),
#     run as the phone's file is; a host file (its `only_on` are the desktop platforms: a phone's run of the matrix skips it);
#   - examples/<app>/e2e/*_phone.json: the phone's file. On a phone it runs as it is; here the file gets the display of a
#     Pixel 8 (`resize` 411 x 915, `set_display_preset pixel8`) and the app is told it is a phone (AZCAL_FORM / AZMEET_FORM=phone:
#     a desktop is no touch platform, which the form factor "auto" asks for) - a host copy of the same steps, not another file.
#   - examples/<app>/e2e/host/*_phone.json: the same for what only the host can check: the share sheet. A scripted run records
#     what an app hands to it (`assert_shared`); on a phone the real chooser comes up and nothing is recorded, so these files are
#     not in e2e/ (the QA matrix runs every file there on a phone or a desktop in its own form).
# Each run has a data folder of its own (a first start: no events, no rooms), no meeting server (a port nothing listens on) and the
# headless backend (an in-memory keyring). The pictures of a run land in target/pictures/wp-a/<app>-<file>/, its output in
# target/pictures/wp-a/<app>-<file>.txt.
set +e
only="${1:-}"
out=target/pictures/wp-a
mkdir -p "$out"

# 0. clippy on both apps over a stub libazul (a lint run links nothing; azul-dll's build script refuses a library in the
# profile directory, so the stub lies in a folder of its own): the findings of `-D warnings`, then the patch of what clippy
# can fix by itself (`--fix`: the machine-applicable suggestions), taken as a diff and put back, so the build below is of
# the tree as it was pushed. The patch is an artifact (`target/pictures/wp-a/clippy-fix.patch`): `git apply` it locally.
fast="${WPA_FAST:-}"
clippy_code=0; engine_tests=0; engine_video=0; engine_clippy=0; engine_clippy_features=0
if [ -z "$fast" ]; then
  stub=$(mktemp -d)
  : > "$stub/libazul.so"
  AZ_LINK_PATH="$stub" cargo clippy -p azlin-calendar -p azlin-meet --tests --no-deps -- -D warnings > "$out/clippy.txt" 2>&1
  clippy_code=$?
  echo "=== clippy exit $clippy_code ($(grep -c '^error' "$out/clippy.txt") errors)"
  awk '/^(error|warning)/ {msg=$0} /^ *--> examples\// {print msg " @ " $2}' "$out/clippy.txt" | head -400
  if [ "$clippy_code" != 0 ]; then
    AZ_LINK_PATH="$stub" cargo clippy --fix --allow-dirty --allow-no-vcs -p azlin-calendar -p azlin-meet --tests --no-deps > "$out/clippy-fix.txt" 2>&1
    git diff -- examples/azul-meet apps/calendar > "$out/clippy-fix.patch"
    echo "=== clippy --fix: $(grep -c '^diff --git' "$out/clippy-fix.patch") files, $(wc -c < "$out/clippy-fix.patch") bytes of patch"
    git checkout -- examples/azul-meet apps/calendar
  fi

  # E. the engine files this work touches (layout/src/widgets/shells: the CallShell's gallery cells): the shells' tests of the
  # layout crate and the CI's two strict clippy lines over the layout crates (rust.yml, job `clippy`; the feature set is the one of
  # the `test_lib` job). The findings are in target/pictures/wp-a/engine-*.txt.
  engine_features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"
  cargo test -p azul-layout --lib --features "$engine_features" shells > "$out/engine-shells.txt" 2>&1
  engine_tests=$?
  echo "=== engine: cargo test -p azul-layout --lib shells exit $engine_tests"
  grep -E '^test result|FAILED|panicked|^error' "$out/engine-shells.txt" | head -40
  grep -E 'call_shell' "$out/engine-shells.txt" | head -20
  # the dll's video codec tests: the codec thread's `prepare` step (what a codec needs from the dynamic loader is loaded by the thread
  # that opens it: under a library constructor, which every Android app starts in, a codec thread that asked the loader never got its lock)
  cargo test -p azul-dll --lib --features "${AZ_DLL_FEATURES:-build-dll,test-hooks}" video_codec > "$out/engine-video-codec.txt" 2>&1
  engine_video=$?
  echo "=== engine: cargo test -p azul-dll --lib video_codec exit $engine_video"
  grep -E '^test result|FAILED|panicked|^error|codec_thread' "$out/engine-video-codec.txt" | head -40
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings > "$out/engine-clippy.txt" 2>&1
  engine_clippy=$?
  echo "=== engine: clippy (default features) exit $engine_clippy ($(grep -c '^error' "$out/engine-clippy.txt") errors)"
  awk '/^(error|warning)/ {msg=$0} /^ *--> / {print msg " @ " $2}' "$out/engine-clippy.txt" | head -60
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$engine_features" -- -D warnings > "$out/engine-clippy-features.txt" 2>&1
  engine_clippy_features=$?
  echo "=== engine: clippy (the tests' feature set) exit $engine_clippy_features ($(grep -c '^error' "$out/engine-clippy-features.txt") errors)"
  awk '/^(error|warning)/ {msg=$0} /^ *--> / {print msg " @ " $2}' "$out/engine-clippy-features.txt" | head -60
fi

# a compile error (E....) of the apps: nothing to build or run until it is fixed
if grep -q '^error\[E' "$out/clippy.txt"; then
  echo "=== compile errors above: the library, the tests and the scenarios are not built"
  ls -la "$out"
  exit 1
fi

cargo build -p azul-dll --features "${AZ_DLL_FEATURES:-build-dll,test-hooks}" 2>&1 | tail -3
link=$(mktemp -d)
cp target/debug/libazul.so "$link/"
export AZ_LINK_PATH="$link"
cargo build -p azlin-calendar -p azlin-meet 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -80
# the binaries find the library in the folder the build was pointed at
export LD_LIBRARY_PATH="$link${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
status=0
[ "$clippy_code" = 0 ] || status=1
[ "$engine_tests" = 0 ] || status=1
[ "$engine_video" = 0 ] || status=1
[ "$engine_clippy" = 0 ] || status=1
[ "$engine_clippy_features" = 0 ] || status=1

# The unit tests of both apps first, over the same libazul (build-dll holds what the tests need):
# one library build serves them and the scenarios.
tests_code=0
if [ -z "$fast" ]; then
  cargo test -p azlin-calendar -p azlin-meet --lib --no-fail-fast > "$out/unit-tests.txt" 2>&1
  tests_code=$?
  echo "=== unit tests exit $tests_code"
  awk '/^error/ {p=1} p' "$out/unit-tests.txt" | head -200
  grep -E '^test result|FAILED|panicked|^failures:' "$out/unit-tests.txt" | head -120
  # the kit's command bar (azul-appkit): the rules of the bar and the table checks the apps' commands pass
  cargo test -p azlin-appkit --lib command_bar > "$out/appkit-tests.txt" 2>&1
  appkit_code=$?
  echo "=== azul-appkit command_bar tests exit $appkit_code"
  grep -E '^test result|FAILED|panicked|^failures:' "$out/appkit-tests.txt" | head -40
  [ "$appkit_code" = 0 ] || tests_code=1
  # the phone harness's day-grid steps (pure parts: which scroller is the grid, where it opens, what counts as moved)
  python3 -I scripts/ci/test_mobile_e2e_grid.py > "$out/harness-tests.txt" 2>&1
  harness_code=$?
  echo "=== phone harness grid tests exit $harness_code"
  tail -4 "$out/harness-tests.txt"
  [ "$harness_code" = 0 ] || tests_code=1
fi
[ "$tests_code" = 0 ] || status=1

# The file a phone scenario is run from on the host: the phone's steps behind the display of a Pixel 8, on any platform.
host_copy() { # <phone scenario> <copy to write>
  python3 - "$1" "$2" <<'PY'
import json, os, sys
tests = json.load(open(sys.argv[1]))
if isinstance(tests, dict):
    tests = [tests]

def fill(value):
    # `${REPO}` in a step is the repository root of this run: a file the scenario opens is named from it
    if isinstance(value, str):
        return value.replace("${REPO}", os.getcwd())
    if isinstance(value, list):
        return [fill(v) for v in value]
    if isinstance(value, dict):
        return {k: fill(v) for k, v in value.items()}
    return value

for test in tests:
    test["only_on"] = ["linux", "macos", "windows"]
    test["steps"] = [{"op": "resize", "width": 411, "height": 915}, {"op": "set_display_preset", "preset": "pixel8"}] + fill(test["steps"])
json.dump(tests, open(sys.argv[2], "w"), indent=1)
PY
}

# One scenario file of one app: <app> <scenario file> <form: desktop | phone>
run_file() {
  local app="$1" path="$2" form="$3"
  local stem label bin data file
  stem=$(basename "$path" .json)
  [ -z "${WPA_FILES:-}" ] || echo "$stem" | grep -Eq "$WPA_FILES" || return 0
  label="$app-$stem"
  bin="$PWD/target/debug/$app"
  data=$(mktemp -d)
  file="$PWD/$path"
  if [ "$form" = phone ]; then
    file="$data/$stem.host.json"
    host_copy "$PWD/$path" "$file"
  fi
  mkdir -p "$out/$label"
  # a battery for the status slot: the headless run reads it at every query
  echo "battery 72 discharging" > "$data/battery"
  if [ "$app" = AzCalendar ]; then
    AZ_E2E="$file" AZ_E2E_SHOT_DIR="$PWD/$out/$label" AZ_BACKEND=headless AZ_LOG=off AZ_BATTERY_STATE_FILE="$data/battery" \
      AZLIN_DATA="$data/azlin" AZLIN_CONFIG=off AZCAL_FORM="$form" \
      timeout 600 "$bin" --data "$data/calendar" --worker http://127.0.0.1:9 --mode light --language en > "$out/$label.txt" 2>&1
  else
    # a phone's first start has no meetings service set (the emulator's run says so): the phone files run the same way here
    worker=(--worker http://127.0.0.1:9)
    [ "$form" = phone ] && worker=()
    AZ_E2E="$file" AZ_E2E_SHOT_DIR="$PWD/$out/$label" AZ_BACKEND=headless AZ_LOG=off AZ_BATTERY_STATE_FILE="$data/battery" \
      AZLIN_DATA="$data/azlin" AZLIN_CONFIG=off AZMEET_FORM="$form" \
      timeout 600 "$bin" --data-dir "$data/meet" --name Ada "${worker[@]}" --relay off --mode light --language en > "$out/$label.txt" 2>&1
  fi
  local code=$?
  echo "=== scenario $label ($form) exit $code"
  grep -E "^test |^---- |test result|step [0-9]+: |^\[e2e\] picture" "$out/$label.txt" | head -160
  [ "$code" = 0 ] || status=1
}

for app in AzCalendar AzMeet; do
  [ -z "$only" ] || [ "$only" = "$app" ] || continue
  case "$app" in
    AzCalendar) dir=apps/calendar/e2e ;;
    AzMeet) dir=examples/azul-meet/e2e ;;
  esac
  for path in "$dir"/*_desktop.json; do
    [ -f "$path" ] && run_file "$app" "$path" desktop
  done
  for path in "$dir"/*_phone.json "$dir"/*_sizes.json "$dir"/host/*_phone.json; do
    [ -f "$path" ] && run_file "$app" "$path" phone
  done
done

# A real call between two instances of AzMeet on this machine: Ada and Ben dial each other directly over iroh (no meetings service at
# any point), the words of the call are the same on both sides, and each decodes the other's video (scripts/azmeet_e2e.py, phase dial).
if [ -z "$fast" ] && { [ -z "$only" ] || [ "$only" = AzMeet ]; }; then
  mkdir -p "$out/dial"
  python3 scripts/azmeet_e2e.py --bin "$PWD/target/debug/AzMeet" --phases dial --out "$out/dial" --timeout 240 > "$out/dial.txt" 2>&1
  dial_code=$?
  echo "=== two instances dial each other exit $dial_code"
  tail -30 "$out/dial.txt"
  [ "$dial_code" = 0 ] || status=1
fi

ls -la "$out"
# what a download would cost: every picture with its size in bytes
find "$out" -name '*.png' -printf '%s %p\n' | sort -k2 | head -300
exit "$status"
