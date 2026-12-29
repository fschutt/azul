#!/usr/bin/env bash
# clang-probe.sh: how to call the clang of the clang/clang package so that it compiles C, native against WASM, for the sqlite3.c measurement.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 bash libs/azci-tools/wasmer-perf/clang-probe.sh' --lineage wperf-clangp --artifacts $'azci-out/wasmer-perf/*'
# Run 49319779234 (real.sh) guessed the sysroot from the first stdio.h it found (a libc++ wrapper header): the native clang did not find stdio.h and the WASM clang failed after the
# cold run. This script prints what the package holds (folders, every stdio.h, crt files), then compiles a small file and sqlite3.c with the candidate sysroots, native and WASM,
# with the complete first lines of every error, and times the ones that work (3 rounds, md5 of the object).
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
. "$HERE/common.sh"
wp_setup clangp
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"; ROUNDS="${ROUNDS:-3}"
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; W="$WP_ENGINE_FILE"
unset GH_TOKEN GITHUB_TOKEN
toolurl() { python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]))' "$TB/libs/azci-tools/tools.json" "$1"; }
get "$T/dl/clang.webc" "$(toolurl clang)" || { echo "RESULT | clangp | blocked | no clang.webc"; exit 1; }
sudo apt-get install -y -qq clang-16 time >/dev/null 2>&1 || sudo apt-get install -y -qq clang time >/dev/null 2>&1
NCL="$(command -v clang-16 || command -v clang)"
echo "RESULT | clangp | native | $("$NCL" --version | head -n 1)"
P="$T/clang-pkg"; mkdir -p "$P"
"$W" package unpack "$T/dl/clang.webc" -o "$P" --format webc --overwrite > "$T/log/unpack.log" 2>&1 || "$W" package unpack "$T/dl/clang.webc" --out-dir "$P" >> "$T/log/unpack.log" 2>&1
echo "RESULT | clangp | package | $(find "$P" -type f | wc -l) files | top folders: $(cd "$P" && find . -maxdepth 2 -type d | sort | head -n 40 | tr '\n' ' ')"
echo "RESULT | clangp | package | manifest and atoms: $(find "$P" -maxdepth 2 \( -name '*.toml' -o -name '*.wasm' -o -name '*.json' \) -printf '%P %s; ' | cut -c1-600)"
for f in $(find "$P" -maxdepth 2 -name 'wasmer.toml' | head -n 1); do echo "RESULT | clangp | wasmer.toml | $(grep -a -E '^(name|module|command|entrypoint|\[\[command|\[fs|source|\[dependencies)|^"?/' "$f" | head -n 30 | tr '\n' ' ' | cut -c1-700)"; done
"$W" inspect "$T/dl/clang.webc" > "$T/log/inspect.log" 2>&1; echo "RESULT | clangp | inspect | $(grep -a -i -E 'command|entrypoint|atom|volume|mount' "$T/log/inspect.log" | head -n 20 | tr '\n' ' ' | cut -c1-900)"
echo "RESULT | clangp | every stdio.h | $(find "$P" -name stdio.h | head -n 12 | sed "s|$P/||" | tr '\n' ' ')"
echo "RESULT | clangp | crt and libc | $(find "$P" \( -name 'crt1*.o' -o -name 'libc.a' \) | head -n 8 | sed "s|$P/||" | tr '\n' ' ')"
mkdir -p "$T/h" "$T/csrc"
printf '#include <stdio.h>\nint main(void) { printf("hello\\n"); return 0; }\n' > "$T/h/hello.c"
get "$T/csrc/sqlite.zip" https://www.sqlite.org/2024/sqlite-amalgamation-3460100.zip && python3 -I -m zipfile -e "$T/csrc/sqlite.zip" "$T/csrc"
SQL="$(find "$T/csrc" -name sqlite3.c | head -n 1)"; cp "$SQL" "$SQL.keep" 2>/dev/null; CD="$(dirname "$SQL")"
echo "=================== native: every folder that has include/stdio.h or include/wasm32-wasi/stdio.h as a sysroot"
GOOD=()
while read -r d; do
  sr="${d%/include*}"
  "$NCL" --target=wasm32-wasi --sysroot="$sr" -c "$T/h/hello.c" -o "$T/h/n.o" > "$T/log/n-hello.log" 2>&1; rc=$?
  echo "RESULT | clangp | native sysroot ${sr#$P/} | hello.c exit $rc | $(head -c 300 "$T/log/n-hello.log" | tr '\n' ' ')"
  [ $rc = 0 ] && GOOD+=("$sr")
done < <(find "$P" -name stdio.h \( -path '*/include/stdio.h' -o -path '*/include/wasm32-wasi/stdio.h' \) -printf '%h\n' | sort -u)
echo "=================== WASM: the clang of the package"
PW="$W run --cranelift $T/dl/clang.webc --volume $T/h:/h --cwd /h"
try() { # <label> <arguments of wasmer run after the volumes>
  local label="$1"; shift
  timeout 300 "$W" run --cranelift "$T/dl/clang.webc" --volume "$T/h:/h" --volume "$CD:/c" --cwd /h "$@" > "$T/log/w-$label.log" 2>&1; local rc=$?
  echo "RESULT | clangp | WASM $label | exit $rc | $(grep -a -v -i 'warning: -Wl\|^$' "$T/log/w-$label.log" | head -c 600 | tr '\n' ' ')"
  return $rc
}
try default-hello -- -c --target=wasm32-wasi hello.c -o w1.o
try entrypoint-hello --entrypoint clang -- -c --target=wasm32-wasi hello.c -o w2.o
try version --entrypoint clang -- --version
try verbose-hello -- -v -c --target=wasm32-wasi hello.c -o w3.o
echo "=================== sqlite3.c"
FL=(-O2 -c -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL)
for sr in "${GOOD[@]:-}"; do
  [ -n "$sr" ] || continue
  for i in $(seq 1 "$ROUNDS"); do
    /usr/bin/time -f "%e %U %S %M" -o "$T/t-n-$i" "$NCL" --target=wasm32-wasi --sysroot="$sr" "${FL[@]}" "$SQL" -o "$T/h/nsq.o" > "$T/log/n-sq-$i.log" 2>&1
    echo "RESULT | clangp | native sqlite3.c -O2 round $i | sysroot ${sr#$P/} | $(tail -n 1 "$T/t-n-$i") | wall user system maxrss_kB | md5 $(md5sum "$T/h/nsq.o" 2>/dev/null | cut -c1-12) | $(head -c 200 "$T/log/n-sq-$i.log" | tr '\n' ' ')"
  done
  break
done
for i in $(seq 1 "$ROUNDS"); do
  /usr/bin/time -f "%e %U %S %M" -o "$T/t-w-$i" "$W" run --cranelift "$T/dl/clang.webc" --volume "$CD:/c" --cwd /c -- --target=wasm32-wasi "${FL[@]}" /c/sqlite3.c -o "/c/wsq-$i.o" > "$T/log/w-sq-$i.log" 2>&1
  echo "RESULT | clangp | WASM sqlite3.c -O2 round $i$([ "$i" = 1 ] && echo ' (cold)') | $(tail -n 1 "$T/t-w-$i") | wall user system maxrss_kB | md5 $(md5sum "$CD/wsq-$i.o" 2>/dev/null | cut -c1-12), $(stat -c %s "$CD/wsq-$i.o" 2>/dev/null || echo 0) bytes | $(grep -a -v -i 'warning: -Wl\|^$' "$T/log/w-sq-$i.log" | head -c 300 | tr '\n' ' ')"
done
echo "RESULT | clangp | done | $((SECONDS - START)) s"
