#!/usr/bin/env bash
# rekey-check.sh: do the bytes of an LLVM artifact depend on the patches of Wasmer?
#   The artifacts of runs 49018810775 (x86) and 49022772426 (Arm) carry the patch_set key sha384:6c0b3f65... The patch files of two patches changed since
#   (features-remembered and exec-cache), so the key of tools.json is now sha384:32890837... If the compile of a module gives the same bytes with both patch
#   sets, the stored artifacts can get the new key (a metadata change). If it does not, the LLVM runs are done again with the rebuilt engine.
#   scripts/remote.sh run <branch> ubuntu-24.04 'OLD_REV=<full sha of the last commit with the old patch files> STORED_RUN=<artifact-llvm run> bash libs/azci-tools/experiments/rekey-check.sh' --lineage azci-exp
#   (ubuntu-22.04-arm for the aarch64 artifacts; the script reads the machine type)
#   MODULES='rustc clang:clang-16' (or the word all) compares other modules than the default 'cargo python:python'; BUDGET_MIN (default 105) stops
#   starting modules when that many minutes of the job are used (the job of remote.yml ends after 120 minutes).
# Steps, each with RESULT lines:
#   1. The old patch set (tools.json and patch files of OLD_REV, read with git show) and the new one (the checkout): both keys are printed and the old one is
#      compared with OLD_SET (default: the key of the stored artifacts).
#   2. Two trees of Wasmer 7.6.0, one with each patch set, built with the LLVM backend (one target directory, so the dependencies are built once).
#   3. The modules cargo.wasm (the store's cargo) and python (the atom of the python package of tools.json), each compiled on LLVM with each of the two
#      binaries, same target, same named CPU baseline as artifact-llvm.sh. The sha256 of the four files and the verdict identical or DIFFERENT.
#   4. If STORED_RUN is given: the same modules against the artifacts that run made (the sha256 of the file in its azci-out/artifacts). Only meaningful when
#      the LLVM of this runner is the one of that run (the version is printed).
# Nothing is uploaded to the tool store. It compiles only; no foreign code runs except the compiler of Wasmer on the modules.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-rekey"
mkdir -p "$T"/{dl,log,atoms,art,old,new}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
START=$SECONDS
: "${OLD_REV:?OLD_REV (a full commit sha with the old patch files)}"
OLD_SET="${OLD_SET:-sha384:6c0b3f650d71e5acf17fbd2d530f0b360c70623dcf95567205c558ba56d73f5cbc8330c5bb7da4041aceeb58adc69892}"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')$(grep -m1 -E '^CPU part' /proc/cpuinfo | sed 's/^/ /' | tr -s ' \t') | $(. /etc/os-release; echo "$PRETTY_NAME")"
case "$(uname -m)" in
  aarch64) TRIPLE=aarch64-unknown-linux-gnu; CPU=armv8-neon; FEATS=(-m neon) ;;
  *) TRIPLE=x86_64-unknown-linux-gnu; CPU=x86-64-v3; FEATS=(-m sse2 -m sse3 -m ssse3 -m sse4.1 -m sse4.2 -m popcnt -m avx -m avx2 -m bmi -m bmi2 -m fma -m lzcnt) ;;
esac
echo "baseline: $CPU = ${FEATS[*]}, target $TRIPLE"

echo "=================== 0. the files of the stored artifacts (before the foreign code, the token is still set)"
if [ -n "${STORED_RUN:-}" ]; then
  gh run download "$STORED_RUN" --repo fschutt/azul -n remote-Linux -D "$T/stored" > "$T/log/stored.log" 2>&1
  echo "download of the files of run $STORED_RUN: exit $?, $(find "$T/stored" -type f -name '*.wasmu' 2>/dev/null | wc -l) .wasmu files"
fi
git -C "$REPO" fetch -q --depth 1 origin "$OLD_REV" > "$T/log/fetch.log" 2>&1; echo "fetch of $OLD_REV: exit $?"
git -C "$REPO" cat-file -e "$OLD_REV^{commit}" 2>/dev/null || { cat "$T/log/fetch.log" | cut -c1-200; echo "RESULT | rekey | blocked | the commit $OLD_REV is not here"; exit 0; }
unset GH_TOKEN GITHUB_TOKEN # not for foreign code

echo "=================== 1. LLVM 23 from apt.llvm.org"
get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev > "$T/log/apt-dev.log" 2>&1; echo "apt dev exit $?"
LC="$(ls /usr/lib/llvm-23/bin/llvm-config 2>/dev/null || command -v llvm-config-23)"
[ -x "$LC" ] || { echo "RESULT | rekey | blocked | no llvm-config for 23"; exit 0; }
LLVM_VER="$("$LC" --version 2>&1 | head -n 1)"
echo "RESULT | llvm | $LLVM_VER"

# apply_set <rev or -> <work tree> <file for the patch_set>: tools.json and the patch files of the revision (git show) or of the checkout (-)
cat > "$T/apply.py" <<'PYX'
import hashlib, json, os, subprocess, sys
repo, rev, ws, out = sys.argv[1:5]
def read(path):
    if rev == "-":
        p = os.path.join(repo, path)
        return open(p, "rb").read() if os.path.isfile(p) else None
    r = subprocess.run(["git", "-C", repo, "show", "%s:%s" % (rev, path)], capture_output=True)
    return r.stdout if r.returncode == 0 else None
spec = json.loads(read("libs/azci-tools/tools.json"))
shas = []
for t in spec["tools"]:
    if t["name"] != "wasmer":
        continue
    for p in t["patches"]:
        shas.append(p["sha384"])
        body = read(p["file"])
        name = p["file"].split("/")[-1]
        if body is None:
            print("patch %s: not in this revision, not applied" % name)
            continue
        if hashlib.sha384(body).hexdigest() != p["sha384"]:
            print("patch %s: the file does not have the sha384 of tools.json" % name)
        tmp = os.path.join(os.path.dirname(out), "apply-" + name)
        open(tmp, "wb").write(body)
        r = subprocess.run(["git", "apply", tmp], cwd=ws, capture_output=True, text=True)
        print("%s %s" % ("applied" if r.returncode == 0 else "FAILED " + r.stderr.strip()[:200], name))
key = "sha384:" + hashlib.sha384("".join(s + "\n" for s in shas).encode()).hexdigest()
open(out, "w").write(key)
print("patch_set (%d patches): %s" % (len(shas), key))
PYX

build_one() { # <label: old or new> <revision or -> : source tree, patches, build, copy of the binary
  local label="$1" rev="$2" ws="$T/$1/wasmer-src" t0=$SECONDS
  git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$ws" 2>&1 | tail -n 2
  (cd "$ws" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1)
  python3 -I "$T/apply.py" "$REPO" "$rev" "$ws" "$T/$label/patch-set.txt"
  (cd "$ws" && CARGO_TARGET_DIR="$T/target" LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 timeout 4200 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass,llvm --bin wasmer --locked > "$T/log/build-$label.log" 2>&1; echo "cargo exit $?")
  cp "$T/target/release/wasmer" "$T/wasmer-$label" 2>/dev/null || { tail -n 15 "$T/log/build-$label.log" | cut -c1-200; return 1; }
  echo "RESULT | build | $label | $((SECONDS - t0)) s | patch_set $(cat "$T/$label/patch-set.txt") | $("$T/wasmer-$label" --version) | sha256 $(sha256sum "$T/wasmer-$label" | cut -c1-16)"
}
echo "=================== 2. the two builds of Wasmer 7.6.0 with the LLVM backend"
build_one old "$OLD_REV" || { echo "RESULT | rekey | blocked | no old build"; exit 0; }
build_one new - || { echo "RESULT | rekey | blocked | no new build"; exit 0; }
OLDKEY="$(cat "$T/old/patch-set.txt")"; NEWKEY="$(cat "$T/new/patch-set.txt")"
echo "RESULT | patch_set | old $OLDKEY | $([ "$OLDKEY" = "$OLD_SET" ] && echo "equals the key of the stored artifacts" || echo "DIFFERS from OLD_SET $OLD_SET") | new $NEWKEY | $([ "$OLDKEY" != "$NEWKEY" ] && echo "the two keys differ" || echo "THE KEYS ARE THE SAME, nothing to test")"

echo "=================== 3. the modules"
# MODULES: names as artifact-llvm.sh gives them, in the order to compare (default: cargo python:python, the check of run 49029546399), or the word all
# (rustc first, then cargo, then the others from the smallest).
WANT="${MODULES:-cargo python:python}"
ALLM="$T/modules-all.txt"; : > "$ALLM"
want() { [ "$WANT" = all ] || [[ " $WANT " == *" $1 "* ]]; }
if want rustc; then
  (cd "$T/dl" && mkdir -p rust && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts > /dev/null 2>&1 && tar -xzf ./*.tgz)
  echo "rustc $T/dl/rust/package/bin/rustc.wasm" >> "$ALLM"
fi
if want cargo; then
  (cd "$T/dl" && mkdir -p cargo && cd cargo && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts > /dev/null 2>&1 && tar -xzf ./*.tgz)
  echo "cargo $T/dl/cargo/package/bin/cargo.wasm" >> "$ALLM"
fi
if [ "$WANT" = all ]; then NEEDW="python node node-quickjs clang coreutils bash curl tar grep sed find gzip"
else NEEDW="$(for w in $WANT; do case "$w" in (rustc | cargo) ;; (*) echo "${w%%:*}" ;; esac; done | sort -u | tr '\n' ' ')"; fi
python3 -I - "$HERE/../tools.json" "$NEEDW" > "$T/webc.list" <<'PYX'
import json, sys
need = sys.argv[2].split()
for t in json.load(open(sys.argv[1]))["tools"]:
    if t.get("url") and t.get("sha256") and t["name"] in need:
        print(t["name"], t["url"], t["sha256"])
PYX
while read -r n u s; do
  get "$T/dl/$n.webc" "$u" && [ "$(sha256sum "$T/dl/$n.webc" | cut -d' ' -f1)" = "$s" ] || { echo "no $n"; continue; }
  "$T/wasmer-new" package unpack "$T/dl/$n.webc" -o "$T/atoms/$n" --format webc --overwrite > "$T/log/unpack-$n.log" 2>&1 \
    || { echo "unpack $n failed: $(tail -n 2 "$T/log/unpack-$n.log" | cut -c1-160)"; continue; }
  for f in $(find "$T/atoms/$n" -type f -size +10k); do
    [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' \n')" = "0061736d" ] && echo "$n:$(basename "$f") $f" >> "$ALLM"
  done
done < "$T/webc.list"
MODS="$T/modules.txt"
python3 -I - "$ALLM" "$WANT" > "$MODS" <<'PYX'
import os, sys
rows = [l.split(" ", 1) for l in open(sys.argv[1]).read().splitlines()]
rows = [(n, p.strip()) for n, p in rows]
want = sys.argv[2].split()
if want == ["all"]:
    rows.sort(key=lambda r: (0 if r[0] == "rustc" else 1 if r[0] == "cargo" else 2, os.path.getsize(r[1])))
else:
    order = {w: i for i, w in enumerate(want)}
    rows = sorted((r for r in rows if r[0] in order), key=lambda r: order[r[0]])
for n, p in rows:
    print(n, p)
PYX
while read -r name wasm; do echo "module $name $(stat -c %s "$wasm") bytes"; done < "$MODS"
TOTAL_MODS="$(wc -l < "$MODS" | tr -d ' ')"

echo "=================== 4. LLVM compile with both binaries, then the comparison"
VERDICT=identical
BUDGET_S=$(( ${BUDGET_MIN:-105} * 60 )); COMPARED=0; SAME=0; SKIPPED=0
while read -r name wasm; do
  safe="${name//:/_}"
  if [ $((SECONDS - START)) -ge "$BUDGET_S" ]; then
    echo "RESULT | rekey | $name | not compared (budget of ${BUDGET_MIN:-105} min, $((SECONDS - START)) s used)"; SKIPPED=$((SKIPPED + 1)); continue
  fi
  for label in old new; do
    t0=$SECONDS
    timeout 3000 "$T/wasmer-$label" compile "$wasm" -o "$T/art/$safe.$label.wasmu" --llvm --target "$TRIPLE" "${FEATS[@]}" < /dev/null > "$T/log/compile-$safe-$label.log" 2>&1
    echo "compile $name with $label: exit $?, $((SECONDS - t0)) s, $(stat -c %s "$T/art/$safe.$label.wasmu" 2>/dev/null || echo 0) bytes"
  done
  so="$(sha256sum "$T/art/$safe.old.wasmu" 2>/dev/null | cut -d' ' -f1)"; sn="$(sha256sum "$T/art/$safe.new.wasmu" 2>/dev/null | cut -d' ' -f1)"
  COMPARED=$((COMPARED + 1))
  if [ -n "$so" ] && [ "$so" = "$sn" ] && cmp -s "$T/art/$safe.old.wasmu" "$T/art/$safe.new.wasmu"; then V=identical; SAME=$((SAME + 1)); else V=DIFFERENT; VERDICT=DIFFERENT; fi
  stored="not compared"
  if [ -n "${STORED_RUN:-}" ]; then
    sf="$(find "$T/stored" -type f -name "$safe.$CPU.llvm.wasmu" 2>/dev/null | head -n 1)"
    if [ -n "$sf" ]; then
      [ "$(sha256sum "$sf" | cut -d' ' -f1)" = "$sn" ] && stored="the new compile equals the artifact of run $STORED_RUN" || stored="the new compile DIFFERS from the artifact of run $STORED_RUN ($(stat -c %s "$sf") bytes; LLVM now $LLVM_VER)"
    else
      stored="no artifact $safe.$CPU.llvm.wasmu in run $STORED_RUN"
    fi
  fi
  echo "RESULT | rekey | $name | old $so | new $sn | $V | $stored"
done < "$MODS"
[ "$SKIPPED" -gt 0 ] && [ "$VERDICT" = identical ] && VERDICT="identical, incomplete"
case "$VERDICT" in
  identical) NOTE="the bytes do not depend on the patch files of these two patches (for the $COMPARED modules compared): the stored artifacts can be re-keyed" ;;
  "identical, incomplete") NOTE="the modules that were compared are identical, $SKIPPED were not compared: run the rest" ;;
  *) NOTE="a module is different (see the lines above): the rule is removed and the LLVM runs are repeated on the rebuilt engine" ;;
esac
echo "RESULT | rekey | verdict | $VERDICT | compared $COMPARED of $TOTAL_MODS modules, $SAME identical, $SKIPPED not compared (budget) | $NOTE | $((SECONDS - START)) s | $TRIPLE $CPU | $LLVM_VER"
