#!/usr/bin/env bash
# part3.sh: tools and languages that our workflows need and the store lacks. One RESULT line per probe. Needs a runner with network.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 bash libs/azci-tools/wasmer-perf/part3.sh' --lineage wperf-part3 --artifacts $'azci-out/wasmer-perf/*'
# SECTIONS (default "reg build kill curl shim lang") picks parts. BUDGET_MIN (default 70) stops starting new probes late.
#   reg    which names exist in the Wasmer registry (GraphQL getPackage)
#   build  small C and C++ tools with the wasixcc of tools.json: unzip, zip, lua 5.4, pkgconf, ninja. Each is built, started and used once.
#   kill   the kill of the WASM bash: a signal to a background job
#   curl   WASM curl: features, https to api.github.com, a request to a server on this machine
#   shim   gh/gh.sh against gh/mock_github.py with bash, curl and jq of this runner (gh/test.sh)
#   lang   the same fixed script native and in WASM: python, php, ruby, lua 5.1, quickjs; go build of a small program
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
. "$HERE/common.sh"
wp_setup part3
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"
SECTIONS="${SECTIONS:-reg build kill curl shim lang}"
BUDGET_MIN="${BUDGET_MIN:-70}"
wp_engine "$STORE_RUN" "$T/engine" || exit 1
W="$WP_ENGINE_FILE"
export WASMER_DIR="$T/home"
S="$T/work"; mkdir -p "$S" "$OUTD/part3"
late() { [ $((SECONDS - START)) -gt $((BUDGET_MIN * 60)) ]; }
has() { case " $SECTIONS " in *" $1 "*) return 0;; esac; return 1; }
toolurl() { python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]))' "$TB/libs/azci-tools/tools.json" "$1"; }
fetch_tool() { [ -s "$T/dl/$1.webc" ] || get "$T/dl/$1.webc" "$(toolurl "$1")"; }
# timeit <rounds> <command...>: the wall seconds of each round, then the median
timeit() {
  local n="$1" i a b ts=""; shift
  for i in $(seq 1 "$n"); do
    a=$(date +%s.%N); "$@" >/dev/null 2>&1; b=$(date +%s.%N)
    ts="$ts $(awk -v a="$a" -v b="$b" 'BEGIN{printf "%.3f", b - a}')"
  done
  echo "$ts" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR]=$1} END{printf "median %.3f s of %d (min %.3f, max %.3f)", v[int((NR+1)/2)], NR, v[1], v[NR]}'
}

if has reg; then
  echo "=================== registry"
  cat > "$T/registry.py" <<'EOF'
import json, sys, urllib.request
names = sys.argv[1:]
def q(query):
    req = urllib.request.Request("https://registry.wasmer.io/graphql", data=json.dumps({"query": query}).encode(), headers={"Content-Type": "application/json", "User-Agent": "wasmer-perf"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)
for n in names:
    try:
        d = q('{ getPackage(name: %s) { name lastVersion { version } } }' % json.dumps(n))
        p = (d.get("data") or {}).get("getPackage")
        print("RESULT | registry | %s | %s" % (n, ("version " + p["lastVersion"]["version"]) if p and p.get("lastVersion") else "not found"))
    except Exception as e:
        print("RESULT | registry | %s | error %s" % (n, str(e)[:100]))
EOF
  python3 -I "$T/registry.py" wasmer/make wasmer/cmake wasmer/ninja wasmer/pkg-config wasmer/pkgconf wasmer/lld wasmer/binutils wasmer/binaryen wasmer/wasm-opt \
    wasmer/unzip wasmer/zip wasmer/procps wasmer/protoc wasmer/protobuf wasmer/sccache wasmer/gh wasmer/openssh wasmer/openssl wasmer/patch wasmer/perl \
    wasmer/lua wasmer/php php/php wasmer/ruby katei/ruby wasmer/go golang/go wasmer/java wasmer/zig fschuett/zig wasmer/dotnet wasmer/swift wasmer/node wasmer/edgejs \
    wasmer/bun wasmer/deno wasmer/yarn wasmer/gawk wasmer/xz wasmer/zstd wasmer/bzip2 wasmer/sqlite wasmer/git wasmer/curl curl/curl wasmer/jq wasmer/vim wasmer/quickjs icedcoffee/lua51 \
    wasmer/python python/python wasmer/bash wasmer/coreutils clang/clang wasmer/ripgrep wasmer/fd wasmer/tar wasmer/gzip wasmer/zlib 2>&1 | tee "$OUTD/part3/registry.txt"
fi

if has build && ! late; then
  echo "=================== build with wasixcc"
  wp_wasixcc || echo "RESULT | wasixcc | FAIL"
  B="$T/build"; mkdir -p "$B"
  # try <name> <url> <smoke command in the source dir, run under wasmer> <build commands...>; prints the sha256 of the source for a later pin
  try() {
    local name="$1" url="$2" smoke="$3"; shift 3
    late && { echo "RESULT | build | $name | skipped (budget)"; return; }
    local d="$B/$name" a b
    mkdir -p "$d"
    get "$B/$name.src" "$url" || { echo "RESULT | build | $name | FAIL | download of $url"; return; }
    echo "RESULT | build | $name | source sha256 $(sha256sum "$B/$name.src" | cut -d' ' -f1) | $url"
    tar -xf "$B/$name.src" -C "$d" --strip-components=1 || { echo "RESULT | build | $name | FAIL | unpack"; return; }
    a=$SECONDS
    ( cd "$d" && for c in "$@"; do echo "+ $c"; timeout 900 bash -c "$c" || exit 1; done ) > "$OUTD/part3/build-$name.log" 2>&1
    local code=$?
    b=$((SECONDS - a))
    if [ $code -ne 0 ]; then
      echo "RESULT | build | $name | FAIL | exit $code after ${b}s | $(grep -m1 -E 'error|Error|undefined|not found' "$OUTD/part3/build-$name.log" | cut -c1-200)"
      tail -n 12 "$OUTD/part3/build-$name.log" | cut -c1-240
      return
    fi
    echo "RESULT | build | $name | built in ${b}s"
    local out
    out="$(cd "$d" && timeout 120 bash -c "$smoke" 2>&1)"
    echo "RESULT | smoke | $name | exit $? | $(echo "$out" | head -n 3 | tr '\n' ' ' | cut -c1-240)"
  }
  python3 -I -c 'import zipfile; z = zipfile.ZipFile("'"$S"'/probe.zip", "w"); z.writestr("a/hello.txt", "hello zip\n"); z.close()'
  mk() { printf '#!/usr/bin/env bash\nexec "%s" run --cranelift "$1" --volume "%s:/w" --cwd /w -- "${@:2}"\n' "$W" "$S" > "$B/runwasm"; chmod +x "$B/runwasm"; }
  mk
  try unzip "https://deb.debian.org/debian/pool/main/u/unzip/unzip_6.0.orig.tar.gz" \
    "cp unzip $S/unzip.wasm && $B/runwasm $S/unzip.wasm -l /w/probe.zip" \
    "make -f unix/Makefile unzip CC=wasixcc LD=wasixcc AS=wasixcc CF='-O2 -I. -DUNIX -Wno-everything' LF2='' LFLAGS1='' L_FLAGS=''" \
    "ls -l unzip"
  try zip "https://deb.debian.org/debian/pool/main/z/zip/zip_3.0.orig.tar.gz" \
    "cp zip $S/zip.wasm && echo data > $S/d.txt && $B/runwasm $S/zip.wasm /w/out.zip d.txt && python3 -m zipfile -l $S/out.zip" \
    "make -f unix/Makefile zip CC=wasixcc LD=wasixcc AS=wasixcc CPP='wasixcc -E' CFLAGS='-O2 -I. -DUNIX -D_FILE_OFFSET_BITS=64 -Wno-everything' LFLAGS1='' LFLAGS2=''" \
    "ls -l zip"
  try lua54 "https://www.lua.org/ftp/lua-5.4.7.tar.gz" \
    "cp src/lua $S/lua54.wasm && $B/runwasm $S/lua54.wasm -e 'print(_VERSION, 6 * 7)'" \
    "make -C src lua CC='wasixcc -std=gnu99' AR='wasixar rcu' RANLIB=wasixranlib CFLAGS='-O2 -DLUA_USE_POSIX' SYSLIBS='' SYSLDFLAGS=''" \
    "ls -l src/lua"
  try pkgconf "https://distfiles.ariadne.space/pkgconf/pkgconf-2.3.0.tar.xz" \
    "cp pkgconf $S/pkgconf.wasm && $B/runwasm $S/pkgconf.wasm --version" \
    "./configure --host=wasm32-wasi CC=wasixcc AR=wasixar RANLIB=wasixranlib --disable-shared --enable-static >/dev/null" \
    "make -j4 pkgconf" \
    "ls -l pkgconf"
  try ninja "https://github.com/ninja-build/ninja/archive/refs/tags/v1.12.1.tar.gz" \
    "cp ninja $S/ninja.wasm && $B/runwasm $S/ninja.wasm --version" \
    "for f in src/build_log src/build src/clean src/clparser src/dyndep src/dyndep_parser src/debug_flags src/depfile_parser src/deps_log src/disk_interface src/edit_distance src/eval_env src/graph src/graphviz src/json src/lexer src/line_printer src/manifest_parser src/metrics src/missing_deps src/parser src/state src/status src/string_piece_util src/tokenpool-gnu-make src/util src/version src/subprocess-posix src/ninja; do wasix++ -O2 -std=c++14 -Wno-everything -c \$f.cc -o \$f.o || exit 1; done" \
    "wasix++ -o ninja src/*.o"
fi

if has kill && ! late; then
  echo "=================== kill in the WASM bash"
  fetch_tool bash
  runb() { timeout 120 "$W" run --cranelift "$T/dl/bash.webc" --entrypoint bash -- "$@"; }
  out="$(runb -c 'type kill; kill -l | head -n 3' 2>&1)"; echo "RESULT | kill | type and list | exit $? | $(echo "$out" | head -n 3 | tr '\n' ' ' | cut -c1-200)"
  out="$(runb -c '(while :; do :; done) & pid=$!; kill $pid; wait $pid; echo "waited $?"' 2>&1)"; echo "RESULT | kill | signal to a background job | $(echo "$out" | tail -n 2 | tr '\n' ' ' | cut -c1-200)"
  out="$(runb -c '(trap "echo got-term; exit 7" TERM; while :; do :; done) & pid=$!; i=0; while [ $i -lt 100000 ]; do i=$((i+1)); done; kill -TERM $pid; wait $pid; echo "waited $?"' 2>&1)"; echo "RESULT | kill | signal to a job with a trap | $(echo "$out" | tail -n 3 | tr '\n' ' ' | cut -c1-200)"
fi

if has curl && ! late; then
  echo "=================== WASM curl"
  fetch_tool curl
  runc() { timeout 120 "$W" run --cranelift --net "$T/dl/curl.webc" --entrypoint curl --volume /etc/ssl/certs:/etc/ssl/certs -- "$@"; }
  out="$(runc --version 2>&1)"; echo "RESULT | curl | version | $(echo "$out" | head -n 1 | cut -c1-120) | $(echo "$out" | grep -m1 -i '^Features' | cut -c1-160) | $(echo "$out" | grep -m1 -i '^Protocols' | cut -c1-160)"
  out="$(runc -sS --cacert /etc/ssl/certs/ca-certificates.crt -w ' http %{http_code}' https://api.github.com/zen 2>&1)"; echo "RESULT | curl | https GET api.github.com/zen | $(echo "$out" | tail -n 2 | tr '\n' ' ' | cut -c1-200)"
  out="$(runc -sS -w ' http %{http_code}' http://api.github.com/zen 2>&1)"; echo "RESULT | curl | http GET api.github.com/zen | $(echo "$out" | tail -n 2 | tr '\n' ' ' | cut -c1-200)"
  PORT=$((20000 + RANDOM % 20000))
  python3 -B "$HERE/gh/mock_github.py" "$PORT" tok "$T/curl-mock.log" & MOCK=$!
  sleep 1
  out="$(runc -sS -H 'Authorization: Bearer tok' -w ' http %{http_code}' "http://127.0.0.1:$PORT/repos/o/r/actions/runs/1/jobs?per_page=2" 2>&1)"; echo "RESULT | curl | GET from a server on this machine | $(echo "$out" | tail -n 2 | cut -c1-160 | tr '\n' ' ')"
  kill "$MOCK" 2>/dev/null
fi

if has shim && ! late; then
  echo "=================== gh stand-in"
  echo "RESULT | shim | tools here | $(bash --version | head -n 1 | cut -c1-40) | $(curl --version | head -n 1 | cut -c1-30) | $(jq --version)"
  GH_TEST_DIR="$T/ghtest" bash "$HERE/gh/test.sh" 2>&1 | tee "$OUTD/part3/gh-test.txt" | grep -v '| ok$' | cut -c1-260
  echo "RESULT | shim | checks ok | $(grep -c '| ok$' "$OUTD/part3/gh-test.txt") of $(grep -c '^RESULT | gh | ' "$OUTD/part3/gh-test.txt") lines"
fi

if has lang && ! late; then
  echo "=================== languages, native and WASM"
  cp "$HERE/progs/lang"/* "$S/" 2>/dev/null
  sudo apt-get update -qq >/dev/null 2>&1
  sudo apt-get install -y -qq php-cli ruby lua5.1 quickjs golang-go >/dev/null 2>&1
  echo "RESULT | native versions | $(python3 --version 2>&1) | $(php --version 2>&1 | head -n 1 | cut -c1-30) | $(ruby --version 2>&1 | cut -c1-30) | $(lua5.1 -v 2>&1 | cut -c1-30) | $(qjs --help 2>&1 | head -n 1 | cut -c1-40) | $(go version 2>&1 | cut -c1-40)"
  # lang <name> "<native command>" "<wasmer run arguments before --, the package first>" "<program arguments>"
  lang() {
    local name="$1" nat="$2" pk="$3" args="$4"
    late && { echo "RESULT | lang | $name | skipped (budget)"; return; }
    local nout wout a b
    nout="$($nat 2>&1 | tail -n 1)"
    echo "RESULT | lang | $name | native | $(timeit 3 $nat) | output $nout"
    a=$(date +%s.%N)
    wout="$(timeout 900 "$W" run --cranelift $pk --volume "$S:/w" --cwd /w -- $args 2>&1 | tail -n 1)"
    b=$(date +%s.%N)
    echo "RESULT | lang | $name | WASM first run (compile and run) | $(awk -v a="$a" -v b="$b" 'BEGIN{printf "%.3f s", b - a}') | output $wout"
    echo "RESULT | lang | $name | WASM warm | $(timeit 3 timeout 900 "$W" run --cranelift $pk --volume "$S:/w" --cwd /w -- $args)"
  }
  cd "$S" || exit 1
  lang python "python3 $S/bench.py" "python/python --entrypoint python" "/w/bench.py"
  lang php "php $S/bench.php" "php/php" "/w/bench.php"
  lang ruby "ruby $S/bench.rb" "katei/ruby" "/w/bench.rb"
  lang lua51 "lua5.1 $S/bench.lua" "icedcoffee/lua51" "/w/bench.lua"
  lang quickjs "qjs $S/bench.js" "wasmer/quickjs" "/w/bench.js"
  # go build of a small program, cold build cache, the same target on both sides
  mkdir -p "$S/go" && cp "$S/hello.go" "$S/go/main.go" && printf 'module probe\n\ngo 1.21\n' > "$S/go/go.mod"
  a=$(date +%s.%N); (cd "$S/go" && GOOS=wasip1 GOARCH=wasm GOCACHE="$S/gocache-native" go build -o "$S/go/native.wasm" . 2>&1 | tail -n 2); b=$(date +%s.%N)
  echo "RESULT | lang | go build (GOOS=wasip1, cold cache) | native $(go version | cut -d' ' -f3) | $(awk -v a="$a" -v b="$b" 'BEGIN{printf "%.1f s", b - a}')"
  if ! late; then
    a=$(date +%s.%N)
    out="$(timeout 900 "$W" run --cranelift golang/go --volume "$S/go:/w" --cwd /w --env GOOS=wasip1 --env GOARCH=wasm --env GOCACHE=/w/gocache --env HOME=/w --env GOFLAGS=-mod=mod -- build -o /w/wasm.wasm . 2>&1 | tail -n 3)"
    b=$(date +%s.%N)
    echo "RESULT | lang | go build (GOOS=wasip1, cold cache) | WASM golang/go | $(awk -v a="$a" -v b="$b" 'BEGIN{printf "%.1f s", b - a}') | $(echo "$out" | tr '\n' ' ' | cut -c1-160) | result file $(stat -c %s "$S/go/wasm.wasm" 2>/dev/null || echo none) bytes"
  fi
fi
echo "RESULT | part3 | total $((SECONDS - START)) s"
