#!/usr/bin/env bash
# font_scan_equal.sh <base ref> <new ref> [heavy]: do two builds of rust-fontconfig find the same fonts, and how long does a COLD scan take?
#
# Builds the `scan_digest` example of rust-fontconfig at both refs (the example of <new ref> is copied into the base checkout, which
# does not have it), runs each on this machine's fonts, and compares the lines: every face of every font file with a digest of its
# pattern and the hash of its file. Then the cold scans: the page cache is dropped (Linux drop_caches, macOS purge, with root) before each run, alternating
# base and new, three of each.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_scan_equal.sh feat/builder-threads feat/scan-stats heavy' --artifacts 'out/equal-*.txt'
set +e
base="${1:?base ref}"
new="${2:?new ref}"
heavy="${3:-}"
mkdir -p out
root="${RUNNER_TEMP:-/tmp}/rfc-equal"
rm -rf "$root"; mkdir -p "$root"
echo "=== machine: $(uname -a)"
if [ "$(uname -s)" = Linux ]; then
  echo "=== cpu: $(grep -m1 'model name' /proc/cpuinfo), cores $(nproc)"
  if [ "$heavy" = heavy ] && sudo -n true 2>/dev/null; then
    sudo apt-get install -y -qq fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-noto-ui-core \
      fonts-freefont-ttf fonts-dejavu-core fonts-liberation > /dev/null 2>&1
  fi
  echo "=== font files: $(find /usr/share/fonts /usr/local/share/fonts -type f 2>/dev/null | wc -l)"
fi
for which in base new; do
  ref="$base"; [ "$which" = new ] && ref="$new"
  git clone -q --branch "$ref" https://github.com/fschutt/rust-fontconfig "$root/$which" || { echo "cannot clone $ref"; exit 3; }
done
cp "$root/new/examples/scan_digest.rs" "$root/base/examples/scan_digest.rs"
grep -q 'name = "scan_digest"' "$root/base/Cargo.toml" || printf '\n[[example]]\nname = "scan_digest"\nrequired-features = ["async-registry"]\n' >> "$root/base/Cargo.toml"
for which in base new; do
  ( cd "$root/$which" && echo "=== $which at $(git rev-parse --short HEAD)" && CARGO_TARGET_DIR="$root/$which/target" \
    cargo build --release --features "async-registry" --example scan_digest 2>&1 | tail -4 )
  [ -x "$root/$which/target/release/examples/scan_digest" ] || { echo "$which did not build"; exit 3; }
done

drop() {
  if [ "$(uname -s)" = Linux ] && sudo -n true 2>/dev/null; then sync; echo 3 | sudo tee /proc/sys/vm/drop_caches > /dev/null
  elif [ "$(uname -s)" = Darwin ] && sudo -n true 2>/dev/null; then sync; sudo purge
  fi
}
run() { "$root/$1/target/release/examples/scan_digest" ${2:+--threads $2}; }

echo "##### the faces"
drop; run base > out/equal-base.txt
run new > out/equal-new.txt
head -1 out/equal-base.txt; head -1 out/equal-new.txt
tail -n +2 out/equal-base.txt > "$root/b.txt"; tail -n +2 out/equal-new.txt > "$root/n.txt"
if diff -q "$root/b.txt" "$root/n.txt" > /dev/null; then
  echo "SAME: $(wc -l < "$root/b.txt") faces, every digest equal"
else
  echo "DIFFERENT:"; diff "$root/b.txt" "$root/n.txt" | head -40
  echo "faces only in base: $(comm -23 <(cut -d' ' -f1 "$root/b.txt" | sort) <(cut -d' ' -f1 "$root/n.txt" | sort) | wc -l), only in new: $(comm -13 <(cut -d' ' -f1 "$root/b.txt" | sort) <(cut -d' ' -f1 "$root/n.txt" | sort) | wc -l)"
fi

echo "##### cold scans, alternating (the page cache dropped before each one)"
for round in 1 2 3; do
  for which in base new; do
    drop
    echo "$which round $round: $(run "$which" 2>/dev/null | head -1)"
  done
done | tee out/equal-cold.txt
echo "##### warm scans"
for round in 1 2 3; do
  for which in base new; do
    echo "$which round $round: $(run "$which" 2>/dev/null | head -1)"
  done
done | tee out/equal-warm.txt
echo "##### cold scans of the new build by the number of builder threads (the page cache dropped before each one)"
for round in 1 2 3; do
  for threads in 1 3 8 16 32; do
    drop
    echo "new, $threads builders, round $round: $(run new $threads 2>/dev/null | head -1)"
  done
done | tee out/equal-cold-threads.txt
echo "##### cold scans of the base build by the number of builder threads"
for round in 1 2 3; do
  for threads in 3 16; do
    drop
    echo "base, $threads builders, round $round: $(run base $threads 2>/dev/null | head -1)"
  done
done | tee -a out/equal-cold-threads.txt
