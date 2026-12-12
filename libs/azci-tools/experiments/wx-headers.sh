#!/usr/bin/env bash
# wx-headers.sh: LLVM compiled with the position-independent sysroot of wasixcc (sysroot-exnref-ehpic) says "use of undeclared identifier 'fork'";
# with the sysroot it was built with first (sysroot-exnref-eh) it did not. Where do the two sets of headers differ, and what declares fork?
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/wx-headers.sh'
# Only wasixcc and its sysroots are fetched. The output is capped.
set -uo pipefail
S="${RUNNER_TEMP:-$HOME}/azci-wxh"
mkdir -p "$S/dl" "$S/bin" "$S/w"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export GITHUB_TOKEN="${GH_TOKEN:-}"
get "$S/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $S/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$S/wasixcc.tar.gz" -C "$S/dl"
"$(find "$S/dl" -type f -name wasixccenv | head -n 1)" install-executables "$S/bin" >/dev/null
"$S/bin/wasixccenv" download-all > "$S/setup.log" 2>&1 || echo "download-all failed"
unset GITHUB_TOKEN GH_TOKEN
SR="$HOME/.wasixcc/sysroot"
ls "$SR"
A="$SR/sysroot-exnref-eh/include"; B="$SR/sysroot-exnref-ehpic/include"
echo "=================== fork in unistd.h"
for d in "$A" "$B"; do echo "--- $d"; grep -n -B3 -A1 -E '\bfork\b|vfork' "$d/unistd.h" | head -n 30; done
echo "=================== headers that differ ($A against $B)"
diff -rq "$A" "$B" 2>&1 | head -n 30
echo "=================== unistd.h, the differences"
diff "$A/unistd.h" "$B/unistd.h" 2>&1 | head -n 60
echo "=================== compile a call of fork"
printf '#include <unistd.h>\nint main(void){ return fork(); }\n' > "$S/w/fork.c"
for cfg in "-sPIC=no -sWASM_EXCEPTIONS=exnref" "-sPIC=yes -sWASM_EXCEPTIONS=exnref"; do
  echo "--- $cfg"
  "$S/bin/wasixcc" $cfg -c "$S/w/fork.c" -o "$S/w/fork.o" 2>&1 | head -n 6 | cut -c1-240
done
echo "=================== the same with fork declared by the command line (the way to the LLVM source)"
"$S/bin/wasixcc" -sPIC=yes -sWASM_EXCEPTIONS=exnref -E -dM -x c "$S/w/fork.c" 2>/dev/null | grep -i -E 'wasix|pic|__wasm' | head -n 20
echo "=================== the sysroot named by WASIXCC_SYSROOT: PIC without exceptions"
export WASIXCC_SYSROOT="$SR/sysroot-exnref-ehpic"
printf '#include <unistd.h>\n#include <stdio.h>\nint main(void){ pid_t p = fork(); printf("%%d\\n", (int)p); return 0; }\n' > "$S/w/fork2.c"
printf '#include <string>\n#include <vector>\n#include <cstdio>\nint main(){ std::vector<std::string> v; v.push_back("a"); std::printf("%%zu\\n", v.size()); return 0; }\n' > "$S/w/vec.cpp"
echo "--- C, -fno-exceptions -fPIC, compile and link"
"$S/bin/wasixcc" -O2 -fno-exceptions -fPIC -c "$S/w/fork2.c" -o "$S/w/fork2.o" 2>&1 | head -n 6 | cut -c1-240; echo "compile exit ${PIPESTATUS[0]}"
"$S/bin/wasixcc" -fno-exceptions -fPIC "$S/w/fork2.o" -o "$S/w/fork2.wasm" 2>&1 | head -n 8 | cut -c1-240; echo "link exit ${PIPESTATUS[0]}"; ls -l "$S/w/fork2.wasm" 2>&1 | awk '{print $5, $NF}'
echo "--- C++, -fno-exceptions -fno-rtti -fPIC, compile and link"
"$S/bin/wasix++" -O2 -fno-exceptions -fno-rtti -fPIC -c "$S/w/vec.cpp" -o "$S/w/vec.o" 2>&1 | head -n 6 | cut -c1-240; echo "compile exit ${PIPESTATUS[0]}"
"$S/bin/wasix++" -fno-exceptions -fno-rtti -fPIC "$S/w/vec.o" -o "$S/w/vec.wasm" 2>&1 | head -n 8 | cut -c1-240; echo "link exit ${PIPESTATUS[0]}"; ls -l "$S/w/vec.wasm" 2>&1 | awk '{print $5, $NF}'
echo "--- the same object linked with plain wasm-ld as a position independent main module (what rustc does)"
"$HOME/.wasixcc/llvm/bin/wasm-ld" -pie --export-all --no-gc-sections --unresolved-symbols=ignore-all --import-memory --shared-memory "$SR/sysroot-exnref-ehpic/lib/wasm32-wasi/crt1-command.o" "$S/w/vec.o" -L"$SR/sysroot-exnref-ehpic/lib/wasm32-wasi" -lc++ -lc++abi -lunwind -lc -o "$S/w/vec-pie.wasm" 2>&1 | head -n 10 | cut -c1-240; echo "wasm-ld exit ${PIPESTATUS[0]}"; ls -l "$S/w/vec-pie.wasm" 2>&1 | awk '{print $5, $NF}'
echo "=================== done"
