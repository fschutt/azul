#!/usr/bin/env bash
# font_scan_priority.sh [<rust-fontconfig ref>] [heavy]: what a font scan costs the thread of an app's first frame, by the number
# of builder threads and their scheduling priority.
#
# Builds the `scan_profile` example of rust-fontconfig and runs it with a main thread that computes for 150 ms (in slices of one)
# while each scan runs: the scan's wall time, and how long the main thread's computation took meanwhile (1.00x = the scan did not
# slow it). Each configuration: three scans in one process (the first reads cold files after the cache was dropped, the next two
# read warm files: the processor is the limit), with the builders at the ordinary priority and at the lower one.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_scan_priority.sh perf/builder-priority heavy' --artifacts 'out/priority-*.txt'
#   CPUS=0,1 bash scripts/ci/font_scan_priority.sh ...   (Linux) the scan and the main thread share these processors only: a small phone
#   scripts/remote.sh run <sha> macos-15     'bash scripts/ci/font_scan_priority.sh perf/builder-priority'       --artifacts 'out/priority-*.txt'
set +e
ref="${1:-perf/builder-priority}"
heavy="${2:-}"
mkdir -p out
os="$(uname -s)"
echo "=== runner: $(uname -a)"
case "$os" in
  Linux)
    echo "=== cpu: $(grep -m1 'model name' /proc/cpuinfo), cores $(nproc)"
    if [ "$heavy" = heavy ] && sudo -n true 2>/dev/null; then
      sudo apt-get install -y -qq fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-noto-ui-core \
        fonts-freefont-ttf fonts-dejavu-core fonts-liberation > /dev/null 2>&1
    fi
    ;;
  Darwin)
    echo "=== cpu: $(sysctl -n machdep.cpu.brand_string), cores $(sysctl -n hw.ncpu)"
    ;;
esac
dir="${RUNNER_TEMP:-/tmp}/rfc-scan-priority"
rm -rf "$dir"
git clone -q https://github.com/fschutt/rust-fontconfig "$dir" && git -C "$dir" checkout -q "$ref" || { echo "cannot clone $ref"; exit 3; }
echo "=== rust-fontconfig at $(git -C "$dir" rev-parse --short HEAD) ($ref)"
export CARGO_TARGET_DIR="$dir/target"
( cd "$dir" && cargo build --release --features "async-registry cache" --example scan_profile 2>&1 | tail -3 )
bin="$dir/target/release/examples/scan_profile"
[ -x "$bin" ] || { echo "the example did not build"; exit 3; }

drop() {
  if [ "$os" = Linux ] && sudo -n true 2>/dev/null; then sync; echo 3 | sudo tee /proc/sys/vm/drop_caches > /dev/null
  elif [ "$os" = Darwin ] && sudo -n true 2>/dev/null; then sync; sudo purge
  fi
}

out="out/priority-$os${CPUS:+-cpus-$CPUS}.txt"
run="$bin"
[ -n "${CPUS:-}" ] && run="taskset -c $CPUS $bin"
for threads in 0 8; do
  for priority in normal low; do
    flag=""; [ "$priority" = low ] && flag="--low-priority"
    label="threads $threads ($( [ "$threads" = 0 ] && echo "the default" || echo "$threads" )), $priority priority${CPUS:+, processors $CPUS}"
    echo "##### $label" | tee -a "$out"
    drop
    $run --threads "$threads" $flag --repeat 3 --main-load 150 --top 0 2>&1 \
      | grep -E "^== scan,|main thread:|^scout|^builders began" | tee -a "$out"
  done
done
