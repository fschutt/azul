/* fix: engine | red: nothing
 * A signal wakes a process in epoll_wait, poll, sleep and sigsuspend whenever it comes: also in the moment between the last look and the wait. Two processes
 * play ping-pong with signals as the servers do that wake each other by a handler and a pipe to themselves; one lost signal stands still.
 * (No engine was red here: it is the proof that this was not the fault.) */
#include <sys/epoll.h>
#include "t.h"
static int self[2]; static volatile sig_atomic_t came;
static void on(int s) { int e = errno; came++; write(self[1], "x", 1); errno = e; }
static void ready(void) { pipe(self); fcntl(self[0], F_SETFL, O_NONBLOCK); fcntl(self[1], F_SETFL, O_NONBLOCK); }
/* wait until `want` signals have come; 0 if they do not come in time */
static int await(int want, int how, int e) {
  double end = seconds() + 5; char b[64];
  while (came < want) {
    if (how == 0) { struct epoll_event r; epoll_wait(e, &r, 1, 5000); } else if (how == 1) { struct pollfd p = {self[0], POLLIN, 0}; poll(&p, 1, 5000); }
    if (seconds() > end) return 0; while (read(self[0], b, sizeof b) > 0); }
  return 1;
}
static void play(const char *what, int how, int rounds) {
  came = 0; ready(); int go[2]; pipe(go); pid_t me = getpid(); fflush(stdout); pid_t c = fork();
  if (!c) { close(self[0]); close(self[1]); ready(); came = 0; }
  int e = epoll_create1(0); struct epoll_event v = {.events = EPOLLIN, .data.fd = self[0]}; epoll_ctl(e, EPOLL_CTL_ADD, self[0], &v);
  if (!c) { write(go[1], "r", 1); for (int i = 1; i <= rounds; i++) { if (!await(i, how, e)) _exit(1); kill(me, SIGUSR1); } _exit(0); }
  char b; read(go[0], &b, 1); int i = 1; for (; i <= rounds; i++) { kill(c, SIGUSR1); if (!await(i, how, e)) break; }
  if (i <= rounds) kill(c, SIGKILL); T(i > rounds); ended(what, c); close(e); close(self[0]); close(self[1]); close(go[0]); close(go[1]);
}
int main(void) {
  struct sigaction a = {.sa_handler = on, .sa_flags = SA_RESTART}; sigaction(SIGUSR1, &a, 0);
  play("epoll_wait", 0, 20000); play("poll", 1, 20000); play("epoll_wait again", 0, 20000);
  /* a child that ends while the parent is about to wait: SIGCHLD wakes it, a thousand times */
  signal(SIGCHLD, SIG_DFL); a.sa_handler = on; sigaction(SIGCHLD, &a, 0); came = 0; ready(); int e = epoll_create1(0); struct epoll_event v = {.events = EPOLLIN}; epoll_ctl(e, EPOLL_CTL_ADD, self[0], &v); int n = 0, bad = 0;
  for (int i = 0; i < 1000; i++) { pid_t p = fork(); if (!p) _exit(0); double end = seconds() + 5; while (waitpid(-1, 0, WNOHANG) != p) { struct epoll_event r; char b[64]; epoll_wait(e, &r, 1, 5000); while (read(self[0], b, 64) > 0); if (seconds() > end) { bad++; break; } } n++; if (bad > 2) break; }
  T(n == 1000 && bad == 0);
  return 0;
}
