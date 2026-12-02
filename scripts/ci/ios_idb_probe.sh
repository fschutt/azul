#!/usr/bin/env bash
# ios_idb_probe.sh: ONE macOS job that answers one question: can the iOS Simulator take a REAL touch from the command line on a runner (so that the harness gets taps, swipes and holds on iOS like `adb input` gives
# them on Android: the pan jitter, the hover probe, the keyboard, AzMaps with a finger)? The tool is Facebook's idb (idb_companion from Homebrew's facebook/fb tap and the `fb-idb` client from pip).
# It boots an iPhone, opens the system Settings app (no app build needed: a few minutes), takes a picture, taps the first row with `idb ui tap`, swipes with `idb ui swipe`, takes pictures, and compares them.
#   scripts/remote.sh run <sha> macos-15 'bash scripts/ci/ios_idb_probe.sh' --artifacts 'demo-out/idb-probe/**'
# Result: demo-out/idb-probe/{install.log,list-targets.txt,*.png,compare.txt,verdict.txt}; the verdict line says IDB WORKS or why not.
set -uxo pipefail
# a macOS runner has no GNU `timeout`: a time limit in plain bash (the command's status, 124 when it was stopped at the limit)
limit() {
  local secs="$1"; shift
  "$@" &
  local pid=$!
  ( sleep "$secs"; kill -TERM "$pid" 2>/dev/null; sleep 5; kill -KILL "$pid" 2>/dev/null ) >/dev/null 2>&1 &
  local watcher=$!
  wait "$pid" 2>/dev/null
  local rc=$?
  kill "$watcher" 2>/dev/null; wait "$watcher" 2>/dev/null
  if [ "$rc" -eq 143 ] || [ "$rc" -eq 137 ]; then rc=124; fi
  return "$rc"
}
out=demo-out/idb-probe
mkdir -p "$out"
brew tap facebook/fb >"$out/brew-tap.log" 2>&1 || true
# a recent Homebrew refuses to load a formula from a tap that is not trusted ("Refusing to load formula ... from untrusted tap": run 46902243957 stopped there)
brew trust facebook/fb >>"$out/brew-tap.log" 2>&1 || brew trust --formula facebook/fb/idb-companion >>"$out/brew-tap.log" 2>&1 || true
# a bottle installs in a minute; a build from source (no bottle for this macOS) would take long: stopped after 20 minutes, the verdict says so
limit 1200 brew install idb-companion >"$out/install.log" 2>&1 || { echo "idb-companion did not install (status $?; a build from source takes more than 20 minutes: no bottle for this macOS)" | tee "$out/verdict.txt"; tail -n 20 "$out/install.log"; exit 0; }
limit 300 pip3 install --user fb-idb >>"$out/install.log" 2>&1 || limit 300 python3 -m pip install --user --break-system-packages fb-idb >>"$out/install.log" 2>&1 || true
export PATH="$HOME/Library/Python/3.12/bin:$HOME/Library/Python/3.13/bin:$HOME/Library/Python/3.11/bin:$HOME/.local/bin:$PATH"
command -v idb >/dev/null 2>&1 || { echo "idb client not found" | tee "$out/verdict.txt"; exit 0; }
# a Simulator: the newest iOS runtime, an iPhone 16 Pro when the runner's Xcode has it
udid="$(python3 - <<'PY'
import json, subprocess
def sh(*a): return json.loads(subprocess.check_output(a))
rts = [r for r in sh("xcrun", "simctl", "list", "runtimes", "-j")["runtimes"] if r.get("isAvailable", True) and r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS")]
rts.sort(key=lambda r: [int(x) for x in r["version"].split(".")])
rt = rts[-1]
types = [d for d in sh("xcrun", "simctl", "list", "devicetypes", "-j")["devicetypes"] if d["name"] == "iPhone 16 Pro"] or [d for d in sh("xcrun", "simctl", "list", "devicetypes", "-j")["devicetypes"] if d["name"].startswith("iPhone")]
print(subprocess.check_output(["xcrun", "simctl", "create", "idb-probe", types[0]["identifier"], rt["identifier"]]).decode().strip())
PY
)"
echo "udid $udid"
xcrun simctl boot "$udid" || true
xcrun simctl bootstatus "$udid" -b >"$out/boot.log" 2>&1 || true
xcrun simctl launch "$udid" com.apple.Preferences >"$out/launch.log" 2>&1 || true
sleep 6
xcrun simctl io "$udid" screenshot "$out/1-settings.png"
idb list-targets >"$out/list-targets.txt" 2>&1 || true
# idb talks to the companion of that Simulator: it starts one on demand (`idb_companion --udid`)
(idb_companion --udid "$udid" >"$out/companion.log" 2>&1 &) ; sleep 8
idb connect localhost 10882 >>"$out/list-targets.txt" 2>&1 || true
size="$(xcrun simctl io "$udid" enumerate 2>/dev/null | head -n 5)"; echo "$size" >"$out/io-enumerate.txt"
# a tap on the first row of the Settings list (points, not pixels: an iPhone 16 Pro is 402 x 874 pt), then a swipe up
idb ui tap --udid "$udid" 200 250 >"$out/tap.log" 2>&1 || true
sleep 2
xcrun simctl io "$udid" screenshot "$out/2-after-tap.png"
xcrun simctl terminate "$udid" com.apple.Preferences || true
xcrun simctl launch "$udid" com.apple.Preferences >/dev/null 2>&1 || true
sleep 3
xcrun simctl io "$udid" screenshot "$out/3-settings-again.png"
idb ui swipe --udid "$udid" 200 700 200 200 --duration 0.4 >"$out/swipe.log" 2>&1 || true
sleep 2
xcrun simctl io "$udid" screenshot "$out/4-after-swipe.png"
for pair in "1-settings.png 2-after-tap.png" "3-settings-again.png 4-after-swipe.png"; do
  set -- $pair
  echo "$1 against $2: $(compare -metric AE -fuzz 2% "$out/$1" "$out/$2" null: 2>&1)" >>"$out/compare.txt"
done
cat "$out/compare.txt"
tap_diff="$(compare -metric AE -fuzz 2% "$out/1-settings.png" "$out/2-after-tap.png" null: 2>&1 | tr -d '\n')"
swipe_diff="$(compare -metric AE -fuzz 2% "$out/3-settings-again.png" "$out/4-after-swipe.png" null: 2>&1 | tr -d '\n')"
echo "tap changed ${tap_diff} pixels, swipe changed ${swipe_diff} pixels" | tee "$out/verdict.txt"
if [ "${tap_diff%%.*}" != "0" ] && [ -n "$tap_diff" ]; then echo "IDB WORKS: the tap changed the picture" | tee -a "$out/verdict.txt"; else echo "idb: the tap did not change the picture (see tap.log, companion.log)" | tee -a "$out/verdict.txt"; fi
exit 0
