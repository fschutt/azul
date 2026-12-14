// Spawns one file over and over, then spawns a file that was changed under the same path in four ways.
//
//   wasixcc exec-cache.c -o exec-cache.wasm            (and exec-cache-child.c twice, with -DTAG='"A"' and -DTAG='"B"')
//   wasmer run exec-cache.wasm --volume <dir>:/app -- 40
//
// The program waits three seconds after it wrote the file: the patch does not remember a file changed less than two seconds ago.
// The folder holds child-a.wasm and child-b.wasm: the same size, different bytes (the tag), and a large custom section so that
// reading and hashing the file costs something. The program copies one of them to /app/child.wasm and spawns it. It prints
//   spawn ms: first <ms> median <ms> of <n>
//   step <name>: got <tag>, expected <tag>   (ok or WRONG)
// and ends with 0 only when every step ran the bytes that were on disk at the time of the spawn.
#include <errno.h>
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

#define CHILD "/app/child.wasm"

static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

static char *read_all(const char *path, size_t *len) {
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        perror(path);
        exit(2);
    }
    struct stat st;
    fstat(fd, &st);
    char *buf = malloc(st.st_size);
    size_t got = 0;
    while (got < (size_t)st.st_size) {
        ssize_t n = read(fd, buf + got, st.st_size - got);
        if (n <= 0) {
            perror("read");
            exit(2);
        }
        got += n;
    }
    close(fd);
    *len = got;
    return buf;
}

// writes the bytes of `src` into `dst`; the same inode when it exists (O_TRUNC), a new one after unlink
static void write_file(const char *dst, const char *bytes, size_t len) {
    int fd = open(dst, O_WRONLY | O_CREAT | O_TRUNC, 0755);
    if (fd < 0) {
        perror(dst);
        exit(2);
    }
    size_t put = 0;
    while (put < len) {
        ssize_t n = write(fd, bytes + put, len - put);
        if (n <= 0) {
            perror("write");
            exit(2);
        }
        put += n;
    }
    close(fd);
}

static void set_mtime(const char *path, const struct timespec *mtime) {
    struct timespec times[2] = {*mtime, *mtime};
    if (utimensat(AT_FDCWD, path, times, 0) != 0) {
        perror("utimensat");
        exit(2);
    }
}

// spawns CHILD, returns the first line it printed
static char *spawn_child(char *out, size_t n, double *ms) {
    int fds[2];
    if (pipe(fds) != 0) {
        perror("pipe");
        exit(2);
    }
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, fds[1], 1);
    posix_spawn_file_actions_addclose(&actions, fds[0]);
    char *args[] = {CHILD, NULL};
    pid_t pid;
    double t0 = now_ms();
    int err = posix_spawn(&pid, CHILD, &actions, NULL, args, environ);
    if (ms) {
        *ms = now_ms() - t0;
    }
    close(fds[1]);
    if (err) {
        snprintf(out, n, "posix_spawn: %s", strerror(err));
        close(fds[0]);
        return out;
    }
    ssize_t got = read(fds[0], out, n - 1);
    out[got > 0 ? got : 0] = 0;
    char *nl = strchr(out, '\n');
    if (nl) {
        *nl = 0;
    }
    close(fds[0]);
    int status = 0;
    waitpid(pid, &status, 0);
    return out;
}

static int failed = 0;

static void step(const char *name, const char *expected) {
    char out[64];
    spawn_child(out, sizeof out, NULL);
    int ok = strcmp(out, expected) == 0;
    printf("step %s: got %s, expected %s%s\n", name, out, expected, ok ? "" : "  WRONG");
    failed |= !ok;
}

static int cmp_double(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    return x < y ? -1 : x > y;
}

int main(int argc, char **argv) {
    int rounds = argc > 1 ? atoi(argv[1]) : 40;
    size_t la, lb;
    char *a = read_all("/app/child-a.wasm", &la);
    char *b = read_all("/app/child-b.wasm", &lb);
    if (la != lb) {
        printf("child-a.wasm and child-b.wasm differ in size: %zu and %zu\n", la, lb);
        return 2;
    }
    unlink(CHILD);
    write_file(CHILD, a, la);
    // the engine remembers only a file that is older than two seconds (see the patch): wait, then spawn
    sleep(3);

    double first = 0, *ms = calloc(rounds, sizeof(double));
    char out[64];
    for (int i = 0; i < rounds + 1; i++) {
        double t;
        spawn_child(out, sizeof out, &t);
        if (strcmp(out, "A") != 0) {
            printf("spawn %d printed %s, expected A  WRONG\n", i, out);
            failed = 1;
        }
        if (i == 0) {
            first = t;
        } else {
            ms[i - 1] = t;
        }
    }
    qsort(ms, rounds, sizeof(double), cmp_double);
    printf("spawn ms: first %.1f median %.1f of %d\n", first, ms[rounds / 2], rounds);

    struct stat st;
    // 1: the same inode, the same size, other bytes, and the modification time put back to what it was
    stat(CHILD, &st);
    struct timespec old = st.st_mtim;
    write_file(CHILD, b, lb);
    set_mtime(CHILD, &old);
    step("rewritten in place, same size, mtime put back", "B");
    // 2: in place again, the time not touched
    write_file(CHILD, a, la);
    step("rewritten in place, new mtime", "A");
    // 3: a new file renamed over the old one
    write_file("/app/child.tmp", b, lb);
    rename("/app/child.tmp", CHILD);
    step("renamed over", "B");
    // 4: removed and created again, the modification time put back to the one of the file before
    stat(CHILD, &st);
    old = st.st_mtim;
    unlink(CHILD);
    write_file(CHILD, a, la);
    set_mtime(CHILD, &old);
    step("removed and created again, mtime put back", "A");
    // 5: and the first file spawned again after all of that
    step("spawned again, nothing changed", "A");

    puts(failed ? "exec-cache: WRONG" : "exec-cache: all steps ran the bytes on disk");
    return failed;
}
