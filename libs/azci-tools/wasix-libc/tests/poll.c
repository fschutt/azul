/* fix: 0050 | red: differs
 * poll and select: POLLPRI is not POLLIN, exception sets, descriptors that are not open, the end of a pipe, fractions of a second. */
#include <sys/ioctl.h>
#include <sys/select.h>
#include "t.h"
static void on(int s) { (void)s; write(1, "too long\n", 9); _exit(1); }
static const char *ev(int r) { static char b[64]; b[0] = 0; if (r & POLLIN) strcat(b, " IN"); if (r & POLLOUT) strcat(b, " OUT"); if (r & POLLPRI) strcat(b, " PRI"); if (r & (POLLHUP | POLLERR)) strcpy(b, " END"); /* Linux: a pipe only POLLHUP, a socket POLLIN with it; here always with POLLIN */ if (r & POLLNVAL) strcat(b, " NVAL"); return b[0] ? b : " -"; }
static void ask(const char *w, int fd, int events, int ms) { struct pollfd p = {fd, events, 77}; double t = seconds(); int r = poll(&p, 1, ms); t = seconds() - t; printf("%s: %d%s%s\n", w, r, r < 0 ? err(errno) : ev(p.revents), ms <= 0 ? "" : t > ms / 1000.0 - 0.02 ? " waited" : " at once"); fflush(stdout); }
int main(void) {
  signal(SIGALRM, on); alarm(20); int p[2], q[2], n = -7; pipe(p); T(POLLPRI != POLLIN && POLLPRI != POLLOUT);
  R(ioctl(p[0], FIONREAD, &n)); T(n == 0); ask("empty, IN", p[0], POLLIN, 300); ask("empty, PRI", p[0], POLLPRI, 300); ask("empty, nothing", p[0], 0, 300); write(p[1], "abc", 3); R(ioctl(p[0], FIONREAD, &n)); T(n == 3);
  ask("data, IN", p[0], POLLIN, 300); ask("data, IN PRI", p[0], POLLIN | POLLPRI, 300); ask("data, PRI", p[0], POLLPRI, 300); ask("data, nothing", p[0], 0, 0); ask("write end, OUT", p[1], POLLOUT, 300); ask("closed number", 987, POLLIN, 300); ask("closed number, nothing", 987, 0, -1); ask("negative", -1, POLLIN, 200);
  struct pollfd two[2] = {{987, POLLIN, 0}, {p[0], POLLIN, 0}}; R(poll(two, 2, -1)); printf("%s /", ev(two[0].revents)); puts(ev(two[1].revents));
  fd_set r, w, e; FD_ZERO(&r); FD_ZERO(&w); FD_ZERO(&e); FD_SET(p[0], &r); FD_SET(p[1], &w); FD_SET(p[0], &e); FD_SET(p[1], &e); struct timeval v = {2, 0}; R(select(p[1] + 1, &r, &w, &e, &v)); T(FD_ISSET(p[0], &r) && FD_ISSET(p[1], &w) && !FD_ISSET(p[0], &e) && !FD_ISSET(p[1], &e));
  FD_ZERO(&e); FD_SET(p[0], &e); v.tv_sec = 0; v.tv_usec = 200000; double t = seconds(); R(select(p[0] + 1, 0, 0, &e, &v)); T(seconds() - t > 0.18 && !FD_ISSET(p[0], &e)); FD_SET(p[0], &e); R(select(0, 0, 0, &e, &v)); char c[3]; read(p[0], c, 3); FD_ZERO(&r); FD_SET(p[0], &r); v.tv_usec = 0; R(select(p[0] + 1, &r, 0, 0, &v)); T(!FD_ISSET(p[0], &r));
  pipe(q); close(q[0]); close(q[1]); FD_ZERO(&r); FD_SET(q[0], &r); R(select(q[0] + 1, &r, 0, 0, &v)); FD_ZERO(&e); FD_SET(q[0], &e); R(select(q[0] + 1, 0, 0, &e, &v)); v.tv_usec = -1; R(select(0, 0, 0, 0, &v)); R(select(-1, 0, 0, 0, 0));
  fflush(stdout); pid_t k = fork(); if (!k) { nap(200); _exit(0); } close(p[1]); ask("the writer goes, IN", p[0], POLLIN, 5000); ask("the writer is gone, nothing", p[0], 0, 5000); ended("writer", k); FD_ZERO(&r); FD_SET(p[0], &r); R(select(p[0] + 1, &r, 0, 0, 0)); R(read(p[0], c, 1));
  return 0;
}
