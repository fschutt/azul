/* fix: 0042 | red: compile | in memory too
 * flock, fcntl record locks and lockf between two processes. */
#include <sys/file.h>
#include "t.h"
static int range(int d, int cmd, int type, off_t start, off_t len, struct flock *out) { struct flock l = {.l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = len}; int r = fcntl(d, cmd, &l); if (out) *out = l; return r; }
int main(void) {
  int d = open("f", O_CREAT | O_RDWR, 0644), e = open("f", O_RDWR), ro = open("f", O_RDONLY); write(d, "0123456789", 10); pid_t me = getpid(); struct flock l;
  R(flock(d, LOCK_EX)); R(flock(e, LOCK_EX | LOCK_NB)); R(flock(e, LOCK_SH | LOCK_NB)); R(flock(d, LOCK_SH)); R(flock(e, LOCK_SH | LOCK_NB)); R(flock(d, LOCK_UN)); R(flock(e, LOCK_UN)); R(flock(d, 16)); R(flock(-1, LOCK_SH));
  R(flock(d, LOCK_EX)); CHILD("child", R(flock(d, LOCK_EX | LOCK_NB)); int n = open("f", O_RDWR); R(flock(n, LOCK_EX | LOCK_NB))); fflush(stdout);
  int p[2]; pipe(p); pid_t c = fork(); if (!c) { int n = open("f", O_RDWR); double t = seconds(); write(p[1], "r", 1); int r = flock(n, LOCK_EX); _exit(r == 0 && seconds() - t > 0.15 ? 0 : 1); }
  char b; read(p[0], &b, 1); nap(300); flock(d, LOCK_UN); ended("a waiting child gets the lock", c);
  R(range(d, F_SETLK, F_WRLCK, 2, 3, 0)); R(range(d, F_SETLK, F_WRLCK, 2, 3, 0)); R(range(ro, F_SETLK, F_WRLCK, 0, 1, 0)); R(range(d, F_SETLK, 77, 0, 1, 0)); R(range(d, F_SETLK, F_WRLCK, -3, 1, 0));
  /* ro is the same file: its failed lock above kept the locks */
  CHILD("child", R(range(d, F_SETLK, F_WRLCK, 4, 1, 0)); R(range(d, F_SETLK, F_RDLCK, 4, 1, 0)); R(range(d, F_SETLK, F_WRLCK, 5, 1, 0)); T(range(d, F_GETLK, F_WRLCK, 0, 0, &l) == 0 && l.l_type == F_WRLCK && l.l_start == 2 && l.l_len == 3 && l.l_pid == me); T(range(d, F_GETLK, F_WRLCK, 8, 1, &l) == 0 && l.l_type == F_UNLCK));
  c = fork(); if (!c) { double t = seconds(); int r = range(d, F_SETLKW, F_WRLCK, 2, 1, 0); _exit(r == 0 && seconds() - t > 0.15 ? 0 : 1); } nap(300); R(range(d, F_SETLK, F_UNLCK, 0, 0, 0)); ended("F_SETLKW waits", c);
  lseek(d, 0, SEEK_SET); R(lockf(d, F_LOCK, 4)); CHILD("child", R(lockf(d, F_TLOCK, 4)); R(lockf(d, F_TEST, 4)); lseek(d, 4, SEEK_SET); R(lockf(d, F_TLOCK, 4))); R(lseek(d, 0, SEEK_SET)); R(lockf(d, F_ULOCK, 4)); CHILD("child", lseek(d, 0, SEEK_SET); R(lockf(d, F_TEST, 4))); R(lockf(d, 55, 0));
  /* closing any descriptor of the file drops the record locks of the process */
  R(range(d, F_SETLK, F_WRLCK, 0, 0, 0)); close(e); CHILD("child", R(range(d, F_SETLK, F_WRLCK, 0, 0, 0)));
  return 0;
}
