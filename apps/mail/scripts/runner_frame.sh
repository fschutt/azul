#!/usr/bin/env bash
# The frame's end-to-end runs and its pictures on a GitHub runner (the bindings must be generated first):
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash apps/mail/scripts/runner_frame.sh' --codegen \
#       --artifacts $'target/pictures/azmail/*\ntarget/pictures/azmail/e2e/*/*'
#
# A libazul with the debug server, the E2E scripting and the test hooks (`build-dll,test-hooks`:
# `build-dll` already holds the first two), AzMail with its test hooks, then
#   1. the scenario files through the engine's own executor (AZ_E2E=<file>: the app runs the file
#      and exits): apps/mail/e2e_sample/frame.json (the desktop) and frame_phone.json (the
#      phone preset), which need the sample account (`--sample`, so the e2e matrix does not find
#      them), apps/mail/e2e_sample/text_size_scales.json (the phone's frame at the text
#      scales 1.0 / 1.3 / 2.0, which the file sets itself with `set_system_accessibility`), and
#      apps/mail/e2e_sample/text_size_phone_preset.json, the desktop copy of
#      e2e/text_size.json (the phone's own size, no account needed, `only_on` phones: QA runs that
#      one under each system text size), and apps/mail/e2e_sample/list_scroll.json and
#      list_scroll_phone_text_2.json (a long sample mailbox, AZMAIL_SAMPLE_MESSAGES=2000 of a test
#      build: the list scrolled by the mouse wheel to rows far past its window of 200, at the text
#      size 1.0 on a desktop and 2.0 on a phone: the top row, the Preview and the offset exact),
#      and apps/mail/e2e_sample/open_requests.json (the system's open requests, played
#      with `simulate_open`: a mailto link, a link that is none, a file and a text reach the open
#      handler and are answered), and apps/mail/e2e_sample/crypt.json and crypt_phone.json (signed and
#      encrypted mail and the page of the keys, AZMAIL_SAMPLE_CRYPT=1 of a test build);
#   2. `scripts/azmail_e2e.py --phase frame` for the desktop and for the phone preset
#      (`--form phone`, a 411 x 760 window): its checks, and the PNGs of the run (flora, light and
#      dark, the sidebar expanded and as the rail, the Preview with its (?), File's location, the
#      phone's drawer and sheet).
# Everything lands in target/pictures/azmail/.
set +e
out=target/pictures/azmail
mkdir -p "$out/e2e"
cargo build -p azul-dll --features "${AZ_DLL_FEATURES:-build-dll,test-hooks}" 2>&1 | tail -3
link=$(mktemp -d)
cp target/debug/libazul.so "$link/"
export AZ_LINK_PATH="$link"
cargo build -p azlin-mail --features test-hooks 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -60
bin=$PWD/target/debug/AzMail
# the binary finds the library in the folder the build was pointed at
export LD_LIBRARY_PATH="$link${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
status=0

# 1. the scenario files: <file>:<form>:<window size>; AZMAIL_SCENARIOS names others (space separated) and skips the harness
scenarios="${AZMAIL_SCENARIOS:-e2e_sample/frame:desktop:1280x860 e2e_sample/frame_phone:phone:411x760 e2e_sample/text_size_phone_preset:phone:360x640 e2e_sample/text_size_scales:phone:360x640 e2e_sample/list_scroll:desktop:1280x860 e2e_sample/list_scroll_phone_text_2:phone:360x640 e2e_sample/open_requests:desktop:1280x860 e2e_sample/phone_pixel8:auto:412x915 e2e_sample/desktop_showcase:desktop:1280x800 e2e_sample/unread_dot:desktop:1280x860 e2e_sample/unread_dot_phone:phone:411x760 e2e_sample/list_scroll_short_dates:desktop:1280x860 e2e_sample/crypt:desktop:1280x860 e2e_sample/crypt_phone:phone:411x760}"
for scenario in $scenarios; do
  IFS=: read -r path form size <<< "$scenario"
  file=$(basename "$path")
  # the long mailbox: 2000 synthetic messages (a test build only), the others have the sample's four
  case "$file" in list_scroll*) export AZMAIL_SAMPLE_MESSAGES=2000 ;; *) unset AZMAIL_SAMPLE_MESSAGES ;; esac
  # signed and encrypted mail, with keys made for the run (a test build only)
  case "$file" in crypt*) export AZMAIL_SAMPLE_CRYPT=1 ;; *) unset AZMAIL_SAMPLE_CRYPT ;; esac
  # the short dates are asserted as text: the clock times of the sample are local times, so the run is in UTC
  tz=""
  case "$file" in unread_dot*|list_scroll_short_dates) tz="TZ=UTC" ;; esac
  data=$(mktemp -d)
  mkdir -p "$out/e2e/$file"
  scenario_file="$PWD/apps/mail/$path.json"
  # the pictures of the phone's and the desktop's frames are drawn at 2x (a phone's own scale); AZMAIL_DPI=192 does it for every file:
  # one `dpi_changed` step in front of every test of the file
  dpi="${AZMAIL_DPI:-}"
  case "$file" in phone_pixel8|desktop_showcase) dpi="${dpi:-192}" ;; esac
  if [ -n "$dpi" ]; then
    scenario_file="$data/$file.json"
    python3 - "$PWD/apps/mail/$path.json" "$scenario_file" "$dpi" <<'PY'
import json, sys
src, dst, dpi = sys.argv[1], sys.argv[2], int(sys.argv[3])
tests = json.load(open(src, encoding="utf-8"))
for test in tests:
    test["steps"] = [{"op": "dpi_changed", "dpi": dpi}] + test["steps"]
json.dump(tests, open(dst, "w", encoding="utf-8"), indent=1)
PY
  fi
  env ${tz:+"$tz"} AZ_E2E="$scenario_file" AZ_E2E_SHOT_DIR="$PWD/$out/e2e/$file" AZ_BACKEND=headless AZ_LOG=off \
    AZMAIL_DATA="$data/AzMail" AZLIN_DATA="$data" AZLIN_CONFIG=off AZMAIL_FORM="$form" \
    timeout 300 "$bin" --sample --size "$size" --mode light --language en > "$out/e2e-$file.txt" 2>&1
  code=$?
  echo "=== scenario $file ($form, $size) exit $code"
  grep -E "^test |^---- |test result|step [0-9]+: " "$out/e2e-$file.txt" | head -80
  [ "$code" = 0 ] || status=1
done
# the harness runs the sample's four messages: the long mailbox must not stay set for it
unset AZMAIL_SAMPLE_MESSAGES AZMAIL_SAMPLE_CRYPT

# 2. the harness (not when AZMAIL_SCENARIOS asks for other scenario files only)
for form in $([ -z "${AZMAIL_SCENARIOS:-}" ] && echo desktop phone); do
  python3 scripts/azmail_e2e.py --bin "$bin" --phase frame --form "$form" --keep-logs --timeout 240 \
    > "$out/frame-$form.log" 2>&1
  code=$?
  echo "=== frame $form exit $code"
  grep -E "^(ok|FAILED|picture|logs and data)|Traceback|Failure|Error" "$out/frame-$form.log" | head -60
  [ "$code" = 0 ] || status=1
  dir=$(grep -o 'logs and data: .*' "$out/frame-$form.log" | head -1 | sed 's/logs and data: //')
  if [ -n "$dir" ] && [ -d "$dir/screenshots" ]; then
    cp "$dir"/screenshots/*.png "$out/"
  fi
done
ls -la "$out" "$out/e2e"
exit "$status"
