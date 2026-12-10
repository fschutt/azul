#!/usr/bin/env bash
# wp_a_phone_call_job.sh <android|ios>: does AzMeet work in a call on a phone? ONE runner job.
#
#   scripts/remote.sh run <branch> ubuntu-22.04 'bash scripts/ci/wp_a_phone_call_job.sh android' --codegen \
#       --artifacts $'demo-out/qa-e2e/**\n!demo-out/qa-e2e/**/*.mp4\ndemo-out/phone-call/*'
#   scripts/remote.sh run <branch> macos-15 'bash scripts/ci/wp_a_phone_call_job.sh ios' --codegen --artifacts '...'
#
# The phone is the QA build of AzMeet (the `mobile-e2e-iroh` library: the debug server and the call report) on the Android emulator or in the iOS Simulator
# (scripts/ci/e2e_job.sh builds it and boots the phone, scripts/ci/android_qa.sh / ios_qa.sh run the session `call`). The two simulated peers are
# the desktop AzMeet of this runner, built here in release; the meetings service is the stand-in (scripts/meet_standin.py) and the relay is iroh's own in
# dev mode, both on the runner's loopback. scripts/azmeet_phone_proof.py says what is asserted and measured; its verdict is the line
# `=== STEP phone call proof (android|ios): exit N` and the lines `checks, N failed` of the log.
#
# PHONE_CALL_ARGS    more options for the script (e.g. `--phone-sends-video --window 20`)
# PHONE_PACK=1       also write what a person needs to run the same proof against a phone in the hand: the desktop AzMeet with its library and the relay
#                    (demo-out/phone-call/azmeet-phone-proof-<os>-<arch>.tar.gz), and on Android the QA app of the arm64 phone (demo-out/apps/AzMeet-e2e-android-arm64.apk)
# AZ_EMU_CORES       cores of the emulator (default 2 here: the peers need the others)
set +e
# The command text of a run keys the runner's build cache, so the options of a run can also come from this file (not part of a landing)
[ -f scripts/ci/wp_a_phone_call_job.env ] && . scripts/ci/wp_a_phone_call_job.env
platform="${1:?android or ios}"
out=demo-out/phone-call
mkdir -p "$out"
# A macOS runner indexes what the builds write while the call runs (the iOS run 48556547383: load 540 at the start, the peers' event pump at 3 Hz,
# their audio at half the real time). Its indexing goes off for this job.
[ "$(uname -s)" = Darwin ] && sudo -n mdutil -a -i off > /dev/null 2>&1

# 1. the simulated peers: the desktop AzMeet, release build (scripts/ci/wp_a_call_proof.sh builds the same)
cargo build --release -p azul-dll --features build-dll,test-hooks 2>&1 | tail -3
link=$(mktemp -d)
case "$(uname -s)" in
  Darwin) cp target/release/libazul.dylib "$link/" ;;
  *) cp target/release/libazul.so "$link/" ;;
esac
export AZ_LINK_PATH="$link"
cargo build --release -p AzMeet 2>&1 | grep -E "^(error|warning: unused)|-->|Finished" | head -40
export LD_LIBRARY_PATH="$link${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export DYLD_LIBRARY_PATH="$link${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
bin="$PWD/target/release/AzMeet"
[ -x "$bin" ] || { echo "=== STEP desktop AzMeet: no binary at $bin"; exit 1; }
echo "=== STEP desktop AzMeet: built $bin"

# 2. iroh's relay (the version the workspace runs), and the signature check of the stand-in
cargo install iroh-relay@1.2.0 --locked --features server --root "$HOME/.cache/azul/iroh-relay" 2>&1 | tail -3
echo "=== STEP iroh-relay: $([ -x "$HOME/.cache/azul/iroh-relay/bin/iroh-relay" ] && echo built || echo MISSING)"
python3 -m pip install --quiet --user cryptography 2>&1 | tail -2
python3 -c "import cryptography" 2>/dev/null || python3 -m pip install --quiet --user --break-system-packages cryptography 2>&1 | tail -2
python3 -c "import cryptography; print('cryptography', cryptography.__version__)"

# 3. the unit tests of the pieces the proof reads
python3 -I scripts/test_azmeet_phone_proof.py > "$out/phone-proof-tests.txt" 2>&1
tests_code=$?
echo "=== STEP phone proof script tests: exit $tests_code"
tail -4 "$out/phone-proof-tests.txt"

# 3b. AzMeet's own tests of the connection settings (the page the phone's first run goes through)
cargo test --release -p AzMeet --lib -- connection > "$out/azmeet-connection-tests.txt" 2>&1
echo "=== STEP AzMeet connection tests: exit $?"
grep -E "^test result|FAILED|panicked|^error" "$out/azmeet-connection-tests.txt" | head -8

# 4. the phone: the QA app is built and the phone booted by e2e_job.sh, which runs the session `call` on it
export AZ_E2E_LIB=mobile-e2e-iroh
export AZ_QA_SESSION=call
export AZ_QA_CALL_BIN="$bin"
# The emulator's user-mode network carries a direct path badly (run 48526878968: Ada's counters on the direct path to the phone stood at
# sent 99 / received 0 for 20 s, then again for 10 s after the app came back), so on Android the peers take the relay only. The direct path of a
# phone is proven on the iOS Simulator (the host's own network) and by the Pixel 8 steps (a real network).
default_args=""
[ "$platform" = android ] && default_args="--peers-relay-only"
# macos-15 has 3 cores that the Simulator and both desktop peers share (the iOS run 48574957419, with the indexing off: the peers decode 6 pictures a
# second at 184 x 104, the audio, the connections and the keyboard-free flow all pass). Its rates say that pictures flow, not what a phone in the hand reaches.
[ "$platform" = ios ] && default_args="--min-fps 5 --phone-min-fps 2"
export AZ_QA_CALL_ARGS="${PHONE_CALL_ARGS:-$default_args}"
export AZ_EMU_CORES="${AZ_EMU_CORES:-2}"
bash scripts/ci/e2e_job.sh "$platform" AzMeet -
echo "=== STEP e2e_job (session call, $platform): exit $?"

# 4b. the engine's own test of the keyboard that goes down with the field it was up for (dll/src/desktop/shell2/headless/tests/)
cargo test -p azul-dll --lib --features build-dll -- a_field_that_a_rebuild a_focus_that_a_rebuild a_focus_that_an_app a_rebuild_that_keeps_the_field > "$out/engine-keyboard-tests.txt" 2>&1
echo "=== STEP engine keyboard tests: exit $?"
grep -E "^test |^test result|panicked|^error" "$out/engine-keyboard-tests.txt" | head -12
cargo test -p azul-layout --lib -- the_end_of_an_editing_session the_last_soft_keyboard_request > "$out/layout-keyboard-tests.txt" 2>&1
echo "=== STEP layout keyboard tests: exit $?"
grep -E "^test |^test result|panicked|^error" "$out/layout-keyboard-tests.txt" | head -8

# 4c. the landing gates of what this branch touches (PHONE_GATE=1): the engine's clippy as the CI's lint job runs it, and the app's own
if [ -n "${PHONE_GATE:-}" ]; then
  features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/e2e-json,azul-layout/updater"
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings > "$out/gate-clippy-default.txt" 2>&1
  echo "=== STEP gate clippy-default: exit $? ($(grep -c '^error' "$out/gate-clippy-default.txt") errors)"
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$features" -- -D warnings > "$out/gate-clippy-features.txt" 2>&1
  echo "=== STEP gate clippy-features: exit $? ($(grep -c '^error' "$out/gate-clippy-features.txt") errors)"
  cargo clippy -p azul-core --all-targets --features tls-testing -- -D warnings > "$out/gate-clippy-core-tls-testing.txt" 2>&1
  echo "=== STEP gate clippy-core-tls-testing: exit $? ($(grep -c '^error' "$out/gate-clippy-core-tls-testing.txt") errors)"
  bash scripts/ci/wp_a_gate.sh clippy AzMeet > "$out/gate-clippy-azmeet.txt" 2>&1
  echo "=== STEP gate clippy-AzMeet: exit $?"
  grep -E "^=== |^error|^warning: unused" "$out/gate-clippy-azmeet.txt" | head -20
  for f in default features core-tls-testing; do awk '/^(error|warning)/ {msg=$0} /^ *--> / {print msg " @ " $2}' "$out/gate-clippy-$f.txt" | head -30; done
fi

# 5. for a phone in the hand: the desktop side as one archive, and the arm64 QA app
if [ -n "${PHONE_PACK:-}" ]; then
  pack=$(mktemp -d)
  cp "$bin" "$pack/AzMeet"
  cp "$link"/libazul.* "$pack/"
  cp "$HOME/.cache/azul/iroh-relay/bin/iroh-relay" "$pack/" 2>/dev/null
  if [ "$(uname -s)" = Darwin ]; then
    old=$(otool -L "$pack/AzMeet" | awk '/libazul/ {print $1}')
    install_name_tool -change "$old" @executable_path/libazul.dylib "$pack/AzMeet"
    codesign --force --sign - "$pack/AzMeet"
  fi
  tar -czf "$out/azmeet-phone-proof-$(uname -s)-$(uname -m).tar.gz" -C "$pack" $(cd "$pack" && ls)
  ls -la "$out"/azmeet-phone-proof-*.tar.gz
  if [ "$platform" = android ]; then
    AZ_QA_ANDROID_TARGET=aarch64-linux-android AZ_QA_SESSION=none bash scripts/ci/e2e_job.sh android AzMeet -
    echo "=== STEP arm64 QA app: exit $?"
    ls -la demo-out/apps/ | grep -i azmeet
  fi
fi
exit 0
