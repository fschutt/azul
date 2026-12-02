#!/usr/bin/env bash
# font_scan_profile_ios.sh [<rust-fontconfig ref>[,<ref>...]]: where the time of a font scan goes in the iOS Simulator.
#
# Builds the `scan_profile` example of rust-fontconfig for aarch64-apple-ios-sim at each ref (a branch, a tag or a commit), boots a
# Simulator (the newest runtime, a modern iPhone, as ios_smoke.sh picks them) and runs each binary in it with `xcrun simctl spawn`:
# the scout lists the fonts through CoreText there, as it does in an app. Per ref: a cold scan (the disk cache of the Mac purged
# first), a sweep of the builder threads, the slowest files, the manifest and a look at every font file. Two refs in one job (the
# commit before a change and the commit after it) run on the same Simulator and the same Mac, one after the other.
#
#   scripts/remote.sh run <sha> macos-15 'bash scripts/ci/font_scan_profile_ios.sh ed73d92,feat/scan-stats' --artifacts 'out/scan-*.txt'
#   PRIORITY=1 bash scripts/ci/font_scan_profile_ios.sh perf/builder-priority: instead of the cold scan and the sweep, what a scan costs the
#   thread of an app's first frame by builder threads and priority (out/priority-ios-*.txt)
set +e
refs="${1:-feat/scan-stats}"
mkdir -p out
echo "=== runner: $(uname -a)"
echo "=== cpu: $(sysctl -n machdep.cpu.brand_string), cores $(sysctl -n hw.ncpu), vmm $(sysctl -n kern.hv_vmm_present 2>&1), memory $(sysctl -n hw.memsize)"
rustup target add aarch64-apple-ios-sim

bins=(); labels=(); n=0
for ref in $(echo "$refs" | tr ',' ' '); do
  n=$((n + 1))
  dir="${RUNNER_TEMP:-/tmp}/rfc-scan-profile-$n"
  rm -rf "$dir"
  git clone -q https://github.com/fschutt/rust-fontconfig "$dir" && git -C "$dir" checkout -q "$ref" || { echo "cannot clone $ref"; exit 3; }
  label="$(git -C "$dir" rev-parse --short HEAD)"
  ( cd "$dir" && echo "=== rust-fontconfig at $label ($ref)" \
    && CARGO_TARGET_DIR="$dir/target" cargo build --release --target aarch64-apple-ios-sim --features "async-registry cache" --example scan_profile 2>&1 | tail -15 )
  bin="$dir/target/aarch64-apple-ios-sim/release/examples/scan_profile"
  [ -x "$bin" ] || { echo "the example did not build at $ref"; exit 3; }
  bins+=("$bin"); labels+=("$label")
done

pick="$(python3 - <<'PY'
import json, re, subprocess
def sh(*a): return json.loads(subprocess.check_output(a))
runtimes = [r for r in sh("xcrun", "simctl", "list", "runtimes", "-j")["runtimes"]
            if r.get("isAvailable", True) and r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS")]
if not runtimes:
    raise SystemExit("no iOS simulator runtime is installed")
runtimes.sort(key=lambda r: [int(x) for x in r["version"].split(".")])
rt = runtimes[-1]
supported = {d["identifier"] for d in rt.get("supportedDeviceTypes", [])}
types = [d for d in sh("xcrun", "simctl", "list", "devicetypes", "-j")["devicetypes"]
         if d["name"].startswith("iPhone") and (not supported or d["identifier"] in supported)]
def rank(d):
    m = re.search(r"iPhone (\d+)", d["name"])
    plain = not re.search(r"(Pro|Plus|Max|mini|SE|e\b)", d["name"])
    return (int(m.group(1)) if m else 0, plain)
types.sort(key=rank)
print(rt["identifier"], types[-1]["identifier"])
PY
)" || { echo "$pick"; exit 2; }
read -r runtime devtype <<<"$pick"
echo "simulator: $runtime / $devtype"
udid="$(xcrun simctl create azul-scan "$devtype" "$runtime")" || exit 2
trap 'xcrun simctl shutdown "$udid" >/dev/null 2>&1; xcrun simctl delete "$udid" >/dev/null 2>&1' EXIT
boot_start=$(date +%s)
xcrun simctl boot "$udid" || exit 2
xcrun simctl bootstatus "$udid" -b >out/boot.log 2>&1 || { tail -n 20 out/boot.log; exit 2; }
echo "simulator booted in $(( $(date +%s) - boot_start )) s: $udid"
sleep 15

i=0
while [ "$i" -lt "${#bins[@]}" ]; do
  label="${labels[$i]}"
  bin="${bins[$i]}"
  if [ "${PRIORITY:-}" = 1 ]; then
    # What a scan costs the thread of an app's first frame (needs the options of perf/builder-priority): three scans in a process
    # with a main thread that computes for 150 ms while each runs, by builder threads and priority.
    for threads in 0 8; do
      for priority in normal low; do
        flag=""; [ "$priority" = low ] && flag="--low-priority"
        echo "##### iOS Simulator, rust-fontconfig $label: threads $threads, $priority priority" | tee -a "out/priority-ios-$label.txt"
        if sudo -n true 2>/dev/null; then sync; sudo purge; fi
        xcrun simctl spawn "$udid" "$bin" --threads "$threads" $flag --repeat 3 --main-load 150 --top 0 2>&1 \
          | grep -E "^== scan,|main thread:|^scout|^builders began" | tee -a "out/priority-ios-$label.txt"
      done
    done
    i=$((i + 1))
    continue
  fi
  if sudo -n true 2>/dev/null; then sync; sudo purge; else echo "(no root here: the disk cache of the Mac is not emptied)"; fi
  echo "##### iOS Simulator, rust-fontconfig $label: a cold scan"
  xcrun simctl spawn "$udid" "$bin" --top 15 2>&1 | tee "out/scan-ios-$label-cold.txt"
  echo "##### iOS Simulator, rust-fontconfig $label: a sweep of the builder threads, two scans each"
  xcrun simctl spawn "$udid" "$bin" --threads 1 --threads 2 --threads 3 --repeat 2 --top 4 2>&1 | tee "out/scan-ios-$label-sweep.txt"
  i=$((i + 1))
done
