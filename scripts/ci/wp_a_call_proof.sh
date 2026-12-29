#!/usr/bin/env bash
# Does a call between AzMeet processes work? Two, three and four of them on one runner, the meetings service stand-in, iroh over
# loopback, a test pattern and a tone per peer (scripts/azmeet_call_proof.py says what is asserted and measured):
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/wp_a_call_proof.sh' --codegen --artifacts $'target/proof/*'
#
# PROOF_PHASES=two,mesh,relay   the phases (default two,peerchat,mesh,record); relay needs the iroh-relay binary, which this script builds
# PROOF_RELEASE=1               release builds of the library and the app (the numbers of a shipped build); default is debug
# PROOF_PACK=1                  also write the app and its library as target/proof/azmeet-<os>-<arch>.tar.gz
# PROOF_BIN=<AzMeet>            run a binary that is already built (macOS: the library next to it) and build nothing
#
# A build that fails ends the run: the program of an earlier build in target/ is never the one that is proved.
#
# The unit tests of the pieces the proof reads (the audio probe, the call report) run in the gate (wp_a_gate.sh test AzMeet).
set +e
set -o pipefail
out=target/proof
mkdir -p "$out"
phases="${PROOF_PHASES:-two,peerchat,mesh,record}"
status=0

if [ -n "${PROOF_BIN:-}" ]; then
  bin="$PROOF_BIN"
else
  profile=(); dir=debug
  if [ -n "${PROOF_RELEASE:-}" ]; then profile=(--release); dir=release; fi
  cargo build ${profile[@]+"${profile[@]}"} -p azul-dll --features build-dll,test-hooks 2>&1 | tail -3 || { echo "=== the library does not build"; exit 1; }
  link=$(mktemp -d)
  case "$(uname -s)" in
    Darwin) cp target/$dir/libazul.dylib "$link/" ;;
    *) cp target/$dir/libazul.so "$link/" ;;
  esac
  export AZ_LINK_PATH="$link"
  # the lines go to a file first: a grep that finds nothing, or a head that has enough, is no failed build
  cargo build ${profile[@]+"${profile[@]}"} -p azlin-meet > "$out/build.txt" 2>&1
  built=$?
  grep -E "^(error|warning: unused)|-->|Finished" "$out/build.txt" | head -40
  [ "$built" = 0 ] || { echo "=== AzMeet does not build (exit $built)"; exit 1; }
  export LD_LIBRARY_PATH="$link${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export DYLD_LIBRARY_PATH="$link${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
  bin="$PWD/target/$dir/AzMeet"
fi
[ -x "$bin" ] || { echo "=== no AzMeet binary at $bin"; exit 1; }
# PROOF_PACK=1: the app and its library as one archive (an artifact), to try a call between two of one's own computers
if [ -n "${PROOF_PACK:-}" ] && [ -n "${link:-}" ]; then
  pack=$(mktemp -d)
  cp "$bin" "$pack/AzMeet"
  cp "$link"/libazul.* "$pack/"
  if [ "$(uname -s)" = Darwin ]; then
    # the app looks for the library at the path of this runner: it looks next to itself instead (a changed binary is signed again)
    old=$(otool -L "$pack/AzMeet" | awk '/libazul/ {print $1}')
    install_name_tool -change "$old" @executable_path/libazul.dylib "$pack/AzMeet"
    codesign --force --sign - "$pack/AzMeet"
  fi
  tar -czf "$out/azmeet-$(uname -s)-$(uname -m).tar.gz" -C "$pack" AzMeet $(cd "$pack" && ls libazul.*)
  ls -la "$out"/azmeet-*.tar.gz
fi

# the stand-in checks the devices' Ed25519 signatures when this is installed (it says in its answer when it is not)
python3 -m pip install --quiet --user cryptography==51.0.1 2>&1 | tail -2
python3 -c "import cryptography" 2>/dev/null || python3 -m pip install --quiet --user --break-system-packages cryptography==51.0.1 2>&1 | tail -2
python3 -c "import cryptography; print('cryptography', cryptography.__version__)"

case ",$phases," in
  *,relay,*)
    # iroh's own relay, as scripts/iroh_relay_dev.py builds it (the version the workspace runs)
    cargo install iroh-relay@1.2.0 --locked --features server --root "$HOME/.cache/azul/iroh-relay" 2>&1 | tail -3 || { echo "=== the relay does not build"; exit 1; }
    ;;
esac

python3 -I scripts/test_meet_standin.py > "$out/standin-tests.txt" 2>&1
standin_code=$?
echo "=== stand-in tests exit $standin_code"
tail -8 "$out/standin-tests.txt"
[ "$standin_code" = 0 ] || status=1

python3 scripts/azmeet_call_proof.py --bin "$bin" --out "$out" --phases "$phases" 2>&1 | tee "$out/proof.txt" | grep -E "PASS|FAIL|metric|====|checks," | head -400
proof_code=${PIPESTATUS[0]}
echo "=== call proof exit $proof_code"
[ "$proof_code" = 0 ] || status=1
ls -la "$out" | head -60
exit "$status"
