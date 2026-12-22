/* fix: 0049 | red: compile
 * Waiting for a signal: sigsuspend, pause, ppoll and pselect with a mask, sigtimedwait, sigwait. */
#include <sys/select.h>
#include "t.h"
static volatile int ran;
static void on(int s) { (void)s; ran++; }
static pid_t later(int sig, int ms) { fflush(stdout); pid_t me = getpid(), p = fork(); if (!p) { nap(ms); kill(me, sig); _exit(0); } return p; }
int main(void) {
  struct sigaction a = {.sa_handler = on}; sigaction(SIGUSR1, &a, 0); sigset_t b, none, old; sigemptyset(&none); sigemptyset(&b); sigaddset(&b, SIGUSR1); alarm(30); sigprocmask(SIG_BLOCK, &b, &old);
  raise(SIGUSR1); T(ran == 0); R(sigsuspend(&none)); T(ran == 1); pid_t p = later(SIGUSR1, 200); R(sigsuspend(&none)); T(ran == 2); ended("helper", p); sigprocmask(SIG_BLOCK, 0, &old); T(sigismember(&old, SIGUSR1));
  struct pollfd f = {-1, 0, 0}; struct timespec t = {5, 0}, z = {0, 0}, s = {0, 200000000}; raise(SIGUSR1); R(ppoll(&f, 1, &t, &none)); T(ran == 3); p = later(SIGUSR1, 200); R(ppoll(&f, 1, &t, &none)); T(ran == 4); ended("helper", p); raise(SIGUSR1); R(ppoll(&f, 1, &s, 0)); T(ran == 4); R(pselect(0, 0, 0, 0, &t, &none)); T(ran == 5); R(ppoll(&f, 1, &z, &none)); double d = seconds(); R(ppoll(&f, 1, &s, &none)); T(seconds() - d > 0.18);
  int q[2]; pipe(q); fd_set r; FD_ZERO(&r); FD_SET(q[0], &r); write(q[1], "x", 1); R(pselect(q[0] + 1, &r, 0, 0, &t, &none)); T(FD_ISSET(q[0], &r)); t.tv_nsec = -1; R(ppoll(&f, 1, &t, 0)); R(pselect(0, 0, 0, 0, &t, 0)); t.tv_nsec = 0;
  siginfo_t i; raise(SIGUSR1); R(sigtimedwait(&b, &i, &t) == SIGUSR1); T(i.si_signo == SIGUSR1 && ran == 5); R(sigtimedwait(&b, &i, &z)); d = seconds(); R(sigtimedwait(&b, 0, &s)); T(seconds() - d > 0.18); p = later(SIGUSR1, 200); R(sigwaitinfo(&b, &i) == SIGUSR1); ended("helper", p); raise(SIGUSR1); int n = 0; T(sigwait(&b, &n) == 0 && n == SIGUSR1); T(ran == 5);
  sigprocmask(SIG_UNBLOCK, &b, 0); T(ran == 5); p = later(SIGUSR1, 200); R(pause()); T(ran == 6); ended("helper", p);
  return 0;
}
