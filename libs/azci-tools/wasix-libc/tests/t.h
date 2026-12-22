/* t.h: what the test programs share. A program prints what each call answers; run.py runs it natively and in the guest and compares the text, so it
 * prints relations and names, never ids, addresses or raw errno numbers (WASI numbers them in its own way). It works in the folder it starts in. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static inline const char *err(int e) {
  static char other[32];
  switch (e) {
#define E(n) case n: return #n;
    E(EPERM) E(ENOENT) E(ESRCH) E(EINTR) E(EBADF) E(ECHILD) E(EAGAIN) E(EACCES) E(EEXIST) E(ENOTDIR) E(EISDIR) E(EINVAL) E(ENOTTY) E(ERANGE) E(EROFS)
    E(ENOSYS) E(ENOTSUP) E(ENOEXEC) E(ENAMETOOLONG) E(EADDRINUSE) E(ECONNREFUSED) E(EDEADLK) E(ENOTEMPTY) E(ELOOP) E(ESPIPE) E(EISCONN) E(ENOTCONN) E(ETIMEDOUT)
#undef E
  }
  snprintf(other, sizeof other, "errno %d", e);
  return other;
}
/* the call as text, and its result: the number, or the name of the error when it is -1 */
#define R(call) do { errno = 0; long long r_ = (long long)(call); int e_ = errno; if (r_ == -1) printf("%s = %s\n", #call, err(e_)); else printf("%s = %lld\n", #call, r_); fflush(stdout); } while (0)
/* a claim that must hold everywhere */
#define T(claim) do { errno = 0; int r_ = !!(claim); int e_ = errno; printf("%s: %s", #claim, r_ ? "yes" : "NO"); if (!r_ && e_) printf(" (%s)", err(e_)); puts(""); fflush(stdout); } while (0)
static inline double seconds(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
/* run in a child; its end as text */
static inline void ended(const char *what, pid_t p) {
  int st = 0; pid_t w = waitpid(p, &st, 0);
  if (w != p) printf("%s: waitpid %s\n", what, err(errno));
  else if (WIFSIGNALED(st)) printf("%s: signal %d\n", what, WTERMSIG(st));
  else if (WIFEXITED(st)) printf("%s: exit %d\n", what, WEXITSTATUS(st));
  else printf("%s: neither\n", what);
  fflush(stdout);
}
#define CHILD(what, ...) do { fflush(stdout); pid_t p_ = fork(); if (!p_) { __VA_ARGS__; fflush(stdout); _exit(0); } ended(what, p_); } while (0)
static inline void nap(long ms) { struct timespec t = {ms / 1000, ms % 1000 * 1000000}, l; while (nanosleep(&t, &l) && errno == EINTR) t = l; }
