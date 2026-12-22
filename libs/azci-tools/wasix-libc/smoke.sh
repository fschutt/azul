#!/usr/bin/env bash
# wasix-libc/smoke.sh <bundle.tar> <scratch>: the smoke test of the rows wasix-sysroot-<line>. The five sysroots of the file are unpacked as wasixcc
# keeps them, and wasixcc (from ingest.sh: the pinned clang and binaryen) builds one C program against them twice, with exceptions off and on. Both run
# under $WASMER with a folder at /w. The program uses what patches 0001, 0002, 0003, 0005 and 0010 add, and the release sysroots fail it.
# From the line azlin8 on, a second program proves 0034: a child of system(), execv() and execl() sees what its parent set with setenv(). It is its
# own shell (mounted as /bin/sh), so no other package is needed. The lines before azlin8 fail it.
set -euo pipefail
bundle=$1 dir=$2
[ -n "${WASMER:-}" ] || { echo "smoke.sh: WASMER is not set" >&2; exit 2; }
command -v wasixcc > /dev/null || { echo "smoke.sh: no wasixcc on PATH" >&2; exit 2; }
mkdir -p "$dir/bundle" "$dir/sysroot" "$dir/w"
tar -xf "$bundle" -C "$dir/bundle"
for f in "$dir"/bundle/*/*.tar.gz; do
  n=$(basename "$f" .tar.gz)
  mkdir -p "$dir/sysroot/$n"
  tar -xzf "$f" -C "$dir/sysroot/$n" --strip-components=2
done
cat > "$dir/smoke.c" << 'C'
#define _GNU_SOURCE
#include <fcntl.h>
#include <sched.h>
#include <stdio.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <unistd.h>

int main(void) {
    struct stat st;
    cpu_set_t set;
    int fd = open("/w/smoke.txt", O_CREAT | O_WRONLY | O_TRUNC, 0600);
    if (fd < 0 || fstat(fd, &st) != 0) { perror("open, fstat"); return 1; }
    close(fd);
    if ((st.st_mode & 0777) == 0) { printf("fstat gives the permission bits 0\n"); return 1; } /* 0010 */
    fd = open("/w/smoke.txt", 0); /* 0001: the access mode 0 is O_RDONLY */
    if (fd < 0) { perror("open with the access mode 0"); return 1; }
    if (ioctl(fd, FIOCLEX) != 0) { perror("ioctl FIOCLEX"); return 1; } /* 0002 */
    close(fd);
    CPU_ZERO(&set);
    if (sched_getaffinity(0, sizeof set, &set) != 0 || CPU_COUNT(&set) < 1) { perror("sched_getaffinity"); return 1; } /* 0003 */
    if (gettid() <= 0) { printf("gettid gives %d\n", gettid()); return 1; } /* 0005 */
    printf("sysroot ok: mode %o, %d cpus\n", (unsigned)(st.st_mode & 0777), CPU_COUNT(&set));
    return 0;
}
C
cat > "$dir/env.c" << 'C'
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* started as a child ("sh -c STEP", or with STEP): does it have the environment of its parent as it is now? */
static int child(const char *step) {
    const char *v = getenv("AZCI_SMOKE");
    printf("%s: %s\n", step, v ? v : "not set");
    return v && strcmp(v, step) == 0 ? 0 : 9;
}

int main(int argc, char **argv) {
    if (argc == 3 && strcmp(argv[1], "-c") == 0) return child(argv[2]);
    if (argc == 2) return child(argv[1]);
    int st, bad = 0;
    fflush(stdout);
    setenv("AZCI_SMOKE", "system", 1);
    st = system("system");
    bad += !WIFEXITED(st) || WEXITSTATUS(st) != 0;
    for (int i = 0; i < 2; i++) {
        char *step = i ? "execl" : "execv";
        char *args[] = {"sh", step, NULL};
        setenv("AZCI_SMOKE", step, 1);
        pid_t p = vfork();
        if (p == 0) {
            if (i) execl("/bin/sh", "sh", step, (char *)NULL); else execv("/bin/sh", args);
            _exit(8);
        }
        if (p < 0 || waitpid(p, &st, 0) != p || !WIFEXITED(st) || WEXITSTATUS(st) != 0) bad++;
    }
    printf(bad ? "%d of 3 children have an old environment\n" : "environment ok\n", bad);
    return bad != 0;
}
C
line=$(basename "$(find "$dir/bundle" -mindepth 1 -maxdepth 1 -type d | head -n 1)")
line=${line#wasix-sysroot-azlin}
passed=0
for exceptions in no yes; do
  program=$dir/smoke-$exceptions.wasm
  if ! WASIXCC_SYSROOT_PREFIX="$dir/sysroot" WASIXCC_WASM_EXCEPTIONS=$exceptions wasixcc -O1 -o "$program" "$dir/smoke.c" < /dev/null > "$dir/cc-$exceptions.txt" 2>&1; then
    tail -n 20 "$dir/cc-$exceptions.txt"
    echo "exceptions $exceptions: the program does not compile"
    continue
  fi
  out=$("$WASMER" run --volume "$dir/w:/w" "$program" < /dev/null 2>&1) || true
  echo "exceptions $exceptions: $out"
  case "$out" in *"sysroot ok"*) ;; *) continue ;; esac
  if [ "$line" -ge 8 ]; then
    mkdir -p "$dir/bin-$exceptions"
    if ! WASIXCC_SYSROOT_PREFIX="$dir/sysroot" WASIXCC_WASM_EXCEPTIONS=$exceptions wasixcc -O1 -o "$dir/bin-$exceptions/sh" "$dir/env.c" < /dev/null > "$dir/cc-env-$exceptions.txt" 2>&1; then
      tail -n 20 "$dir/cc-env-$exceptions.txt"
      echo "exceptions $exceptions: the environment program does not compile"
      continue
    fi
    cp "$dir/bin-$exceptions/sh" "$dir/env-$exceptions.wasm"
    out=$("$WASMER" run --env AZCI_SMOKE=old --volume "$dir/bin-$exceptions:/bin" "$dir/env-$exceptions.wasm" < /dev/null 2>&1) || true
    echo "exceptions $exceptions: $out"
    case "$out" in *"environment ok"*) ;; *) continue ;; esac
  fi
  passed=$((passed + 1))
done
echo "smoke: $passed of 2 programs ok"
