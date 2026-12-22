/* fix: 0038 | red: differs
 * Which calls a handler interrupts: read, waitpid with and without SA_RESTART, poll and nanosleep always; an ignored signal and a blocked one never. */
#include "t.h"
static volatile int ran;
static volatile double when;
static void on(int s) { (void)s; ran++; when = seconds(); }
/* a line only when it fails: the handler ran before the call began (a slow machine), or during it (a fault) */
static void why(double began, int r) { if (r != -1) printf("not interrupted, the handler ran %.0f ms after the call began\n", (when - began) * 1000); }
static void set(int sig, int flags) { struct sigaction a = {.sa_handler = on, .sa_flags = flags}; ran = 0; sigaction(sig, &a, 0); }
/* a child that signals its parent after 200 ms and writes one byte after 500 ms */
static pid_t helper(int sig, int fd) { fflush(stdout); pid_t me = getpid(), p = fork(); if (!p) { nap(200); kill(me, sig); nap(300); if (fd >= 0) write(fd, "x", 1); _exit(3); } return p; }
int main(void) {
  char c; int p[2], st; pipe(p);
  for (int restart = 0; restart < 2; restart++) {
    printf("%s SA_RESTART\n", restart ? "with" : "without"); set(SIGUSR1, restart ? SA_RESTART : 0);
    pid_t h = helper(SIGUSR1, p[1]); R(read(p[0], &c, 1)); T(ran == 1); if (!restart) R(read(p[0], &c, 1)); ended("helper", h);
    ran = 0; h = helper(SIGUSR1, -1); errno = 0; pid_t w = waitpid(h, &st, 0); printf("waitpid %s ran %d\n", w == h ? "the child" : err(errno), ran); if (w != h) ended("again", h);
    ran = 0; h = helper(SIGUSR1, p[1]); struct pollfd f = {p[0], POLLIN, 0}; double began = seconds(); int r = poll(&f, 1, 3000); printf("poll = %s\n", r == -1 ? err(errno) : "ready"); why(began, r); T(ran == 1); R(read(p[0], &c, 1)); ended("helper", h);
    ran = 0; h = helper(SIGUSR1, -1); struct timespec t = {1, 0}, left = {0, 0}; R(nanosleep(&t, &left)); T(left.tv_sec == 0 && left.tv_nsec > 400000000 && left.tv_nsec < 999000000); ended("helper", h);
  }
  puts("ignored"); signal(SIGUSR1, SIG_IGN); pid_t h = helper(SIGUSR1, p[1]); struct pollfd f = {p[0], POLLIN, 0}; R(poll(&f, 1, 3000)); R(read(p[0], &c, 1)); ended("helper", h);
  puts("default ignored"); h = helper(SIGURG, p[1]); R(poll(&f, 1, 3000)); R(read(p[0], &c, 1)); ended("helper", h);
  puts("blocked"); set(SIGUSR1, 0); sigset_t b; sigemptyset(&b); sigaddset(&b, SIGUSR1); sigprocmask(SIG_BLOCK, &b, 0); h = helper(SIGUSR1, p[1]); R(poll(&f, 1, 3000)); T(ran == 0); R(read(p[0], &c, 1)); ended("helper", h);
  sigset_t q; T(sigpending(&q) == 0 && sigismember(&q, SIGUSR1) == 1); sigprocmask(SIG_UNBLOCK, &b, 0); T(ran == 1);
  puts("fixed"); struct sigaction a = {.sa_handler = on}; R(sigaction(SIGKILL, &a, 0)); R(sigaction(SIGSTOP, &a, 0)); R(sigaction(0, &a, 0)); R(sigaction(1000, &a, 0));
  a.sa_flags = SA_RESTART | SA_NODEFER; sigaction(SIGUSR2, &a, 0); struct sigaction o; T(sigaction(SIGUSR2, 0, &o) == 0 && o.sa_handler == on && (o.sa_flags & (SA_RESTART | SA_NODEFER | SA_RESETHAND)) == (SA_RESTART | SA_NODEFER));
  return 0;
}
