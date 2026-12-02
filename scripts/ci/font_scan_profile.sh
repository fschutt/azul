#!/usr/bin/env bash
# font_scan_profile.sh [<rust-fontconfig ref: a branch, a tag or a commit>] [heavy]: where the time of a font scan goes, on the machine this job runs on.
#
# Builds the `scan_profile` example of rust-fontconfig (branch feat/scan-stats unless another ref is named: the scout's and the
# builders' statistics of the registry) and runs it: a COLD scan (the page cache dropped, Linux), a thread sweep, the slowest
# files, the manifest written and read back, and a look at every font file (what the check of a manifest costs). With `heavy`
# (Linux) the machine gets thousands of font files first (fonts-noto*, freefont, dejavu, liberation: what a desktop has).
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_scan_profile.sh feat/scan-stats heavy' --artifacts 'out/scan-*.txt'
#   scripts/remote.sh run <sha> macos-15     'bash scripts/ci/font_scan_profile.sh feat/scan-stats'       --artifacts 'out/scan-*.txt'
#
# Needs no azul build: the example is a binary of rust-fontconfig alone.
set +e
ref="${1:-feat/scan-stats}"
heavy="${2:-}"
mkdir -p out
os="$(uname -s)"
echo "=== runner: $(uname -a)"
case "$os" in
  Linux)
    echo "=== cpu: $(grep -m1 'model name' /proc/cpuinfo), cores $(nproc), memory $(grep MemTotal /proc/meminfo)"
    if [ "$heavy" = heavy ] && sudo -n true 2>/dev/null; then
      sudo apt-get install -y -qq fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-noto-ui-core \
        fonts-freefont-ttf fonts-dejavu-core fonts-liberation > /dev/null 2>&1
    fi
    echo "=== font files: $(find /usr/share/fonts /usr/local/share/fonts -type f 2>/dev/null | wc -l), size $(du -sh /usr/share/fonts 2>/dev/null | cut -f1)"
    ;;
  Darwin)
    echo "=== cpu: $(sysctl -n machdep.cpu.brand_string), cores $(sysctl -n hw.ncpu), vmm $(sysctl -n kern.hv_vmm_present 2>&1), memory $(sysctl -n hw.memsize)"
    echo "=== font files: $(find /System/Library/Fonts /Library/Fonts /System/Library/AssetsV2 ~/Library/Fonts -type f 2>/dev/null | wc -l)"
    ;;
esac

dir="${RUNNER_TEMP:-/tmp}/rfc-scan-profile"
rm -rf "$dir"
git clone -q https://github.com/fschutt/rust-fontconfig "$dir" && git -C "$dir" checkout -q "$ref" || { echo "cannot clone $ref"; exit 3; }
cd "$dir" || exit 3
echo "=== rust-fontconfig at $(git rev-parse --short HEAD) ($ref)"
export CARGO_TARGET_DIR="$dir/target"   # not the box's shared one: the binary is looked for under the clone
cargo build --release --features "async-registry cache" --example scan_profile 2>&1 | tail -15
bin="$dir/target/release/examples/scan_profile"
[ -x "$bin" ] || { echo "the example did not build"; exit 3; }
cd - > /dev/null || exit 3

tag="$os${heavy:+-heavy}"
echo "##### $tag: COLD (page cache dropped), the default thread count"
if [ "$os" = Linux ] && sudo -n true 2>/dev/null; then
  sync; echo 3 | sudo tee /proc/sys/vm/drop_caches > /dev/null
elif [ "$os" = Darwin ] && sudo -n true 2>/dev/null; then
  sync; sudo purge   # empties the disk cache of the Mac
else
  echo "(no root here: the page cache is as it is, so the first scan is cold only for files nothing has read lately)"
fi
"$bin" --top 15 2>&1 | tee "out/scan-$tag-cold.txt"
echo "##### $tag: WARM, a sweep of the builder threads, two scans each"
"$bin" --threads 1 --threads 2 --threads 3 --threads 4 --threads 8 --repeat 2 --top 4 2>&1 | tee "out/scan-$tag-sweep.txt"
