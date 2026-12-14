# profile.sh: sourced by bench.sh after the three sections. perf record with call graphs of the slowest cases, on the perf engine (frame pointers, symbols,
# --profiler perfmap names the generated code). Each case prints the share of every group (perf-classify.py), the top frames and the top folded stacks
# (perf-fold.py, text only). Files: $OUTD/profile/<case>.{report.txt,folded.txt}.
PROFDIR="$OUTD/profile"; mkdir -p "$PROFDIR"
wp_perf_tools
if [ -z "${PERF:-}" ] || [ -z "${ENGINE_PERF:-}" ]; then
  echo "RESULT | profile | skipped | perf ${PERF:-none}, perf engine ${ENGINE_PERF:-none}"
else
  sys_group() { # the group of sys.c that holds a benchmark
    case "$1" in
      clock_gettime*) echo clock;; getentropy16) echo random;; sched_yield) echo yield;; open_*|dup_close|lseek|fstat) echo open;; stat*) echo stat;;
      read4k|pread4k) echo read;; write4k) echo write;; write1m|read1m) echo big;; create_unlink|mkdir_rmdir|rename) echo create;; readdir*) echo readdir;;
      pipe_1byte) echo pipe;; pipe_2threads*) echo pipe_thr;; thread_*) echo thread;; condvar_*) echo futex;; mutex_*) echo mutex;; mmap_*|malloc_*) echo mmap;;
      spawn_*) echo spawn;; *) echo "$1";;
    esac
  }
  prof() { # prof <label> <home> <command...>
    local label="$1" home="$2"; shift 2
    local data="$T/perf-$label.data"
    WASMER_DIR="$home" WASMER_CACHE_DIR="$home/cache" "$PERF" record -F "${PERF_HZ:-999}" --call-graph fp -o "$data" -- "$@" > "$T/log/perf-$label.out" 2>&1
    echo "RESULT | profile | $label | perf exit $? | $(grep -c . "$T/log/perf-$label.out") lines of output | $("$PERF" report -i "$data" --stdio -g none --sort dso 2>/dev/null | grep -E '^# Samples' | head -n1)"
    "$PERF" report -i "$data" --stdio -g none --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$PROFDIR/$label.report.txt"
    echo "--- profile $label: groups"
    python3 -I "$HERE/perf-classify.py" "$PROFDIR/$label.report.txt" 6 | cut -c1-170
    "$PERF" script -i "$data" -F comm,tid,ip,sym,dso 2>/dev/null > "$T/perf-$label.script"
    echo "--- profile $label: top frames and folded stacks"
    python3 -I "$HERE/perf-fold.py" "$T/perf-$label.script" "$PROFDIR/$label.folded.txt" 30 | cut -c1-230
  }
  PICK="$(python3 -I - "$OUTD" <<'PYX'
import json, os, sys
out = sys.argv[1]
cases = []
try:
    c = json.load(open(out + "/compute.json"))
    r = []
    for key, v in c.items():
        k, e = key.split("|")
        if e == "cranelift" and (k + "|native-clang") in c and c[k + "|native-clang"][0] > 0:
            r.append((v[0] / c[k + "|native-clang"][0], k))
    for ratio, k in sorted(r, reverse=True)[:int(os.environ.get("PROF_KERNELS", "3"))]:
        cases.append("kernel %s %.2f" % (k, ratio))
except Exception as ex:
    print("# compute.json: %s" % ex, file=sys.stderr)
try:
    c = json.load(open(out + "/sys.json"))
    r = []
    for key, v in c.items():
        k, e = key.split("|")
        if e == "cranelift" and (k + "|native") in c and c[k + "|native"][0] > 0:
            r.append((v[0] / c[k + "|native"][0], k))
    for ratio, k in sorted(r, reverse=True)[:int(os.environ.get("PROF_SYS", "4"))]:
        cases.append("sys %s %.2f" % (k, ratio))
except Exception as ex:
    print("# sys.json: %s" % ex, file=sys.stderr)
print("\n".join(cases))
PYX
)"
  echo "profile cases: $(echo "$PICK" | tr '\n' ';')"
  # a warm cache for the perf engine's Cranelift
  PH="$T/homes/prof-cranelift"; mkdir -p "$PH"
  WASMER_DIR="$PH" WASMER_CACHE_DIR="$PH/cache" "$ENGINE_PERF" run --cranelift "${KERNELS_WASM_PROF:-$KERNELS_WASM}" -- fib 1 >/dev/null 2>&1
  [ "$WSYS" = 1 ] && WASMER_DIR="$PH" WASMER_CACHE_DIR="$PH/cache" "$ENGINE_PERF" run --cranelift --volume "$WORK:/work" --env WORKDIR=/work "${SYS_WASM_PROF:-$SYS_WASM}" -- getpid >/dev/null 2>&1
  while read -r kind name ratio; do
    [ -n "$kind" ] || continue
    [ "$(left)" -gt 300 ] || break
    case "$kind" in
      kernel) prof "k-$name" "$PH" "$ENGINE_PERF" run --cranelift --profiler perfmap "${KERNELS_WASM_PROF:-$KERNELS_WASM}" -- "$name" 3 ;;
      sys)    prof "s-$name" "$PH" "$ENGINE_PERF" run --cranelift --profiler perfmap --volume "$WORK:/work" --env WORKDIR=/work --env CHILD=/work/child.wasm "${SYS_WASM_PROF:-$SYS_WASM}" -- "$(sys_group "$name")" ;;
    esac
  done <<< "$PICK"
  # the start of a small program: 20 warm starts in one recording
  WASMER_DIR="$PH" WASMER_CACHE_DIR="$PH/cache" "$ENGINE_PERF" run --cranelift "$HELLO_WASM" >/dev/null 2>&1
  prof "start-hello" "$PH" bash -c "for i in \$(seq 20); do '$ENGINE_PERF' run --cranelift '$HELLO_WASM' > /dev/null; done"
fi
