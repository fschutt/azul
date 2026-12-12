#!/usr/bin/env bash
# grit-slow.sh: why do grit's status and diff take minutes on our repository under Wasmer?
# The same commands run by real git, by grit as a native program and by grit.wasm under wasmer,
# on a scratch clone of azul master, each with a time limit. GRIT_WASM_RUN is the run that built
# grit.wasm (default 48910062516).
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/grit-slow.sh'
set -uo pipefail
REPO="$PWD"
S="${RUNNER_TEMP:-$HOME}/azci-gslow"
mkdir -p "$S/home" "$S/wasm" "$S/patched"
export HOME="$S/home" GIT_CONFIG_NOSYSTEM=1
GRIT_REV="${GRIT_REV:-119389db}"
echo "=================== grit.wasm of run ${GRIT_WASM_RUN:-48910062516} and our patched wasmer"
gh run download "${GRIT_WASM_RUN:-48910062516}" --repo fschutt/azul -n remote-Linux -D "$S/wasm" >/dev/null 2>&1
GW="$(find "$S/wasm" -name grit.wasm | head -n 1)"
gh run download "${WASMER_RUN:-48628373793}" --repo fschutt/azul -n remote-Linux -D "$S/patched" >/dev/null 2>&1
W="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
chmod +x "$W"
ls -la "$GW" "$W"

echo "=================== grit as a native program"
git clone -q --filter=blob:none https://github.com/gitbutlerapp/grit "$S/grit-src" && git -C "$S/grit-src" checkout -q "$GRIT_REV" || exit 1
for p in "$REPO/libs/azci-tools/grit-patches/${GRIT_REV:0:8}"/*.patch; do
  GIT_CEILING_DIRECTORIES="$S" git -C "$S/grit-src" apply "$p" && echo "applied $(basename "$p")"
done
for pin in rust-toolchain.toml rust-toolchain; do [ -e "$S/grit-src/$pin" ] && mv "$S/grit-src/$pin" "$S/grit-src/$pin.off"; done
(cd "$S/grit-src" && CARGO_TARGET_DIR="$REPO/target/grit-native" cargo build --release -p grit-git --bin grit-git --no-default-features 2>&1 | grep -v "^ *Compiling\|^warning\|^ *|\|^ *-->\|^ *=\|^$" | tail -n 25)
GN="$REPO/target/grit-native/release/grit-git"
ls -la "$GN"

echo "=================== scratch repository"
git clone -q --depth 40 --branch master https://github.com/fschutt/azul "$S/repo"
git -C "$S/repo" config user.name azci
git -C "$S/repo" config user.email azci@example.com
echo "files: $(git -C "$S/repo" ls-files | wc -l); size: $(du -sm "$S/repo" | cut -f1) MB; .git: $(du -sm "$S/repo/.git" | cut -f1) MB"
git -C "$S/repo" count-objects -vH

timeit() { # timeit <label> <limit> <command...>
  local label="$1" limit="$2" t0 t1 code
  shift 2
  t0=$(date +%s.%N)
  timeout "$limit" "$@" >"$S/out.txt" 2>"$S/err.txt"
  code=$?
  t1=$(date +%s.%N)
  printf 'RESULT | %-34s | exit %3d | %7.1f s | %s lines | %s\n' "$label" "$code" "$(echo "$t1 - $t0" | bc)" "$(wc -l <"$S/out.txt")" "$(head -c 100 "$S/err.txt" | tr '\n' ' ')"
}
wasm=("$W" run "$GW" --volume "$S/repo:/data" --cwd /data --)

for c in "ls-files" "status --porcelain" "diff --name-status HEAD~5 HEAD" "diff --name-status --no-renames HEAD~5 HEAD" "diff --stat HEAD~3 HEAD"; do
  echo "--- $c"
  # shellcheck disable=SC2086
  timeit "git $c" 120 git -C "$S/repo" $c
  # shellcheck disable=SC2086
  timeit "grit native $c" 120 "$GN" -C "$S/repo" $c
  # shellcheck disable=SC2086
  timeit "grit wasm $c" 180 "${wasm[@]}" $c
done
echo "--- how many files change between HEAD~5 and HEAD"
git -C "$S/repo" diff --name-status HEAD~5 HEAD | cut -c1 | sort | uniq -c
git -C "$S/repo" diff --stat HEAD~5 HEAD | tail -n 1
