/* sys.c: the cost of system calls and of the file system, native against WASIX. sys <name>|all [arg]. One line per benchmark:
 *   S <name> <ops> <ms> <ns per op> <note>
 * WORKDIR (default ".") is the folder of the test files, CHILD the program that the spawn test starts. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <sys/random.h>
#endif

extern char **environ;
static const char *W = ".";
static char path[4096];
static const char *P(const char *name) { snprintf(path, sizeof path, "%s/%s", W, name); return path; }

static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}
static void report(const char *name, long ops, double ms, const char *note) {
  printf("S %s %ld %.3f %.1f %s\n", name, ops, ms, ops ? ms * 1e6 / ops : 0.0, note);
  fflush(stdout);
}
#define BENCH(NAME, OPS, BODY, NOTE) do { long _n = (OPS); double _t0 = now_ms(); BODY; report(NAME, _n, now_ms() - _t0, NOTE); } while (0)

static void fill_file(const char *name, size_t bytes) {
  int fd = open(P(name), O_WRONLY | O_CREAT | O_TRUNC, 0644);
  static char blk[1 << 20];
  for (size_t i = 0; i < sizeof blk; i++) blk[i] = (char)(i * 7);
  for (size_t done = 0; done < bytes; done += sizeof blk) if (write(fd, blk, sizeof blk) < 0) break;
  close(fd);
}

static void t_getpid(void) { volatile int s = 0; BENCH("getpid", 1000000, for (long i = 0; i < _n; i++) s += getpid(), ""); }
static void t_clock(void) {
  struct timespec ts; volatile long s = 0;
  BENCH("clock_gettime", 1000000, for (long i = 0; i < _n; i++) { clock_gettime(CLOCK_MONOTONIC, &ts); s += ts.tv_nsec; }, "monotonic");
  BENCH("clock_gettime_rt", 1000000, for (long i = 0; i < _n; i++) { clock_gettime(CLOCK_REALTIME, &ts); s += ts.tv_nsec; }, "realtime");
}
static void t_random(void) {
  char b[16]; volatile int s = 0;
  BENCH("getentropy16", 200000, for (long i = 0; i < _n; i++) { getentropy(b, 16); s += b[0]; }, "getentropy");
}
static void t_yield(void) { BENCH("sched_yield", 500000, for (long i = 0; i < _n; i++) sched_yield(), ""); }
static void t_open(void) {
  fill_file("f1", 4096);
  BENCH("open_close", 50000, for (long i = 0; i < _n; i++) { int fd = open(P("f1"), O_RDONLY); close(fd); }, "existing file");
  BENCH("open_missing", 50000, for (long i = 0; i < _n; i++) { int fd = open(P("nope"), O_RDONLY); if (fd >= 0) close(fd); }, "ENOENT");
  int fd = open(P("f1"), O_RDONLY);
  BENCH("dup_close", 200000, for (long i = 0; i < _n; i++) { int d = dup(fd); close(d); }, "");
  BENCH("lseek", 500000, for (long i = 0; i < _n; i++) lseek(fd, 0, SEEK_SET), "");
  BENCH("fstat", 300000, for (long i = 0; i < _n; i++) { struct stat st; fstat(fd, &st); }, "");
  close(fd);
}
static void t_stat(void) {
  struct stat st;
  BENCH("stat", 100000, for (long i = 0; i < _n; i++) stat(P("f1"), &st), "existing file");
  BENCH("stat_missing", 100000, for (long i = 0; i < _n; i++) stat(P("nope"), &st), "ENOENT");
}
static void t_read(void) {
  size_t sz = 16u << 20;
  fill_file("f16", sz);
  static char buf[4096];
  int fd = open(P("f16"), O_RDONLY);
  long ops = 0;
  double t0 = now_ms();
  for (int pass = 0; pass < 16; pass++) { lseek(fd, 0, SEEK_SET); ssize_t r; while ((r = read(fd, buf, sizeof buf)) > 0) ops++; }
  char note[64]; double ms = now_ms() - t0;
  snprintf(note, sizeof note, "%.0f MB/s", ops * 4096.0 / 1e6 / (ms / 1e3));
  report("read4k", ops, ms, note);
  ops = 0; t0 = now_ms();
  for (int pass = 0; pass < 4; pass++) for (size_t off = 0; off < sz; off += 4096) { pread(fd, buf, sizeof buf, (off_t)off); ops++; }
  ms = now_ms() - t0; snprintf(note, sizeof note, "%.0f MB/s", ops * 4096.0 / 1e6 / (ms / 1e3)); report("pread4k", ops, ms, note);
  close(fd);
}
static void t_write(void) {
  static char buf[4096];
  memset(buf, 'x', sizeof buf);
  int fd = open(P("w4k"), O_WRONLY | O_CREAT | O_TRUNC, 0644);
  double t0 = now_ms();
  for (long i = 0; i < 32768; i++) write(fd, buf, sizeof buf);
  double ms = now_ms() - t0; char note[64]; snprintf(note, sizeof note, "%.0f MB/s", 32768 * 4096.0 / 1e6 / (ms / 1e3));
  report("write4k", 32768, ms, note);
  close(fd); unlink(P("w4k"));
}
static void t_big(void) {
  static char buf[1 << 20];
  size_t total = 256u << 20;
  memset(buf, 'y', sizeof buf);
  int fd = open(P("big"), O_WRONLY | O_CREAT | O_TRUNC, 0644);
  double t0 = now_ms();
  for (size_t d = 0; d < total; d += sizeof buf) write(fd, buf, sizeof buf);
  double ms = now_ms() - t0; char note[64]; snprintf(note, sizeof note, "%.0f MB/s", total / 1e6 / (ms / 1e3));
  report("write1m", total / sizeof buf, ms, note);
  close(fd);
  fd = open(P("big"), O_RDONLY);
  t0 = now_ms();
  for (size_t d = 0; d < total; d += sizeof buf) read(fd, buf, sizeof buf);
  ms = now_ms() - t0; snprintf(note, sizeof note, "%.0f MB/s", total / 1e6 / (ms / 1e3));
  report("read1m", total / sizeof buf, ms, note);
  close(fd); unlink(P("big"));
}
static void t_create(void) {
  BENCH("create_unlink", 20000, for (long i = 0; i < _n; i++) { int fd = open(P("cu"), O_WRONLY | O_CREAT | O_EXCL, 0644); close(fd); unlink(P("cu")); }, "");
  BENCH("mkdir_rmdir", 10000, for (long i = 0; i < _n; i++) { mkdir(P("md"), 0755); rmdir(P("md")); }, "");
  fill_file("ra", 100);
  char a[4096], b[4096];
  snprintf(a, sizeof a, "%s/ra", W); snprintf(b, sizeof b, "%s/rb", W);
  BENCH("rename", 50000, for (long i = 0; i < _n; i++) { rename(i % 2 ? b : a, i % 2 ? a : b); }, "ping-pong between two names");
}
static void t_readdir(void) {
  mkdir(P("d10k"), 0755);
  char p[4096];
  for (int i = 0; i < 10000; i++) { snprintf(p, sizeof p, "%s/d10k/file%05d", W, i); int fd = open(p, O_WRONLY | O_CREAT, 0644); close(fd); }
  volatile long cnt = 0;
  BENCH("readdir10k", 20, for (long i = 0; i < _n; i++) { DIR *d = opendir(P("d10k")); struct dirent *e; while ((e = readdir(d))) cnt++; closedir(d); }, "10000 entries per pass");
  BENCH("readdir10k_stat", 5, for (long i = 0; i < _n; i++) { DIR *d = opendir(P("d10k")); struct dirent *e; struct stat st; while ((e = readdir(d))) { snprintf(p, sizeof p, "%s/d10k/%s", W, e->d_name); if (stat(p, &st) == 0) cnt++; } closedir(d); }, "stat of every entry");
  for (int i = 0; i < 10000; i++) { snprintf(p, sizeof p, "%s/d10k/file%05d", W, i); unlink(p); }
  rmdir(P("d10k"));
}
static void t_pipe(void) {
  int fds[2]; char c = 'x';
  pipe(fds);
  BENCH("pipe_1byte", 200000, for (long i = 0; i < _n; i++) { write(fds[1], &c, 1); read(fds[0], &c, 1); }, "write and read in one thread");
  close(fds[0]); close(fds[1]);
}
static void *pipe_writer(void *a) {
  int fd = *(int *)a; static char buf[65536]; memset(buf, 'p', sizeof buf);
  for (int i = 0; i < 4096; i++) write(fd, buf, sizeof buf);
  close(fd);
  return 0;
}
static void t_pipe_thr(void) {
  int fds[2]; pipe(fds);
  pthread_t th; static char buf[65536]; long total = 0; ssize_t r;
  double t0 = now_ms();
  pthread_create(&th, 0, pipe_writer, &fds[1]);
  while ((r = read(fds[0], buf, sizeof buf)) > 0) total += r;
  pthread_join(th, 0);
  double ms = now_ms() - t0; char note[64]; snprintf(note, sizeof note, "%.0f MB/s", total / 1e6 / (ms / 1e3));
  report("pipe_2threads_256MiB", total / 65536, ms, note);
  close(fds[0]);
}
static void *empty_thread(void *a) { return a; }
static void t_thread(void) {
  BENCH("thread_create_join", 2000, for (long i = 0; i < _n; i++) { pthread_t th; pthread_create(&th, 0, empty_thread, 0); pthread_join(th, 0); }, "");
}
static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cv = PTHREAD_COND_INITIALIZER;
static int turn = 0;
static void *pp_thread(void *a) {
  long n = (long)a;
  for (long i = 0; i < n; i++) {
    pthread_mutex_lock(&mu);
    while (turn != 1) pthread_cond_wait(&cv, &mu);
    turn = 0; pthread_cond_broadcast(&cv);
    pthread_mutex_unlock(&mu);
  }
  return 0;
}
static void t_futex(void) {
  long n = 50000; pthread_t th;
  double t0 = now_ms();
  pthread_create(&th, 0, pp_thread, (void *)n);
  for (long i = 0; i < n; i++) {
    pthread_mutex_lock(&mu);
    turn = 1; pthread_cond_broadcast(&cv);
    while (turn != 0) pthread_cond_wait(&cv, &mu);
    pthread_mutex_unlock(&mu);
  }
  pthread_join(th, 0);
  report("condvar_pingpong", n, now_ms() - t0, "round trips between two threads");
}
static long shared_counter;
static void *mx_thread(void *a) {
  long n = (long)a;
  for (long i = 0; i < n; i++) { pthread_mutex_lock(&mu); shared_counter++; pthread_mutex_unlock(&mu); }
  return 0;
}
static void t_mutex(void) {
  BENCH("mutex_uncontended", 5000000, for (long i = 0; i < _n; i++) { pthread_mutex_lock(&mu); shared_counter++; pthread_mutex_unlock(&mu); }, "one thread");
  pthread_t th[4];
  double t0 = now_ms();
  for (int i = 0; i < 4; i++) pthread_create(&th[i], 0, mx_thread, (void *)500000);
  for (int i = 0; i < 4; i++) pthread_join(th[i], 0);
  report("mutex_4threads", 2000000, now_ms() - t0, "4 threads, one mutex");
}
static void t_mmap(void) {
  volatile char s = 0;
  BENCH("mmap_munmap_1m", 5000, for (long i = 0; i < _n; i++) { char *p = mmap(0, 1 << 20, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0); p[0] = 1; p[(1 << 20) - 1] = 2; s += p[0]; munmap(p, 1 << 20); }, "anonymous, two pages touched");
  BENCH("malloc_free_big", 2000, for (long i = 0; i < _n; i++) { char *p = malloc(8 << 20); memset(p, 1, 8 << 20); s += p[100]; free(p); }, "8 MiB, memset");
}
static void t_spawn(void) {
  const char *child = getenv("CHILD");
  if (!child) { printf("S spawn 0 0 0 no CHILD\n"); return; }
  char *argv[] = {(char *)child, 0};
  int ok = 0;
  double t0 = now_ms();
  for (int i = 0; i < 100; i++) {
    pid_t pid; int st;
    if (posix_spawn(&pid, child, 0, 0, argv, environ) == 0 && waitpid(pid, &st, 0) == pid && WIFEXITED(st) && WEXITSTATUS(st) == 0) ok++;
  }
  char note[64]; snprintf(note, sizeof note, "%d of 100 ok", ok);
  report("spawn_wait_tiny", 100, now_ms() - t0, note);
}

typedef struct { const char *name; void (*fn)(void); } Test;
static const Test TESTS[] = {{"getpid", t_getpid}, {"clock", t_clock}, {"random", t_random}, {"yield", t_yield}, {"open", t_open}, {"stat", t_stat}, {"read", t_read},
                             {"write", t_write}, {"big", t_big}, {"create", t_create}, {"readdir", t_readdir}, {"pipe", t_pipe}, {"pipe_thr", t_pipe_thr},
                             {"thread", t_thread}, {"futex", t_futex}, {"mutex", t_mutex}, {"mmap", t_mmap}, {"spawn", t_spawn}};

int main(int argc, char **argv) {
  if (getenv("WORKDIR")) W = getenv("WORKDIR");
  const char *which = argc > 1 ? argv[1] : "all";
  int ran = 0;
  for (unsigned i = 0; i < sizeof TESTS / sizeof *TESTS; i++)
    if (!strcmp(which, "all") || !strcmp(which, TESTS[i].name)) { TESTS[i].fn(); ran++; }
  if (!ran) { fprintf(stderr, "unknown test %s\n", which); return 2; }
  return 0;
}
