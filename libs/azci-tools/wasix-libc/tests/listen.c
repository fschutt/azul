/* fix: engine | red: differs | with the network
 * A server that takes one connection each time epoll tells it, with an accept that waits, as PostgreSQL's postmaster does: told once too often it would
 * stand still. Three clients that come and go as fast as they can, five thousand times. */
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include "t.h"
static volatile sig_atomic_t late; static void on(int s) { late++; }
int main(void) {
  int l = socket(AF_INET, SOCK_STREAM, 0); struct sockaddr_in a = {.sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK)}; bind(l, (void *)&a, sizeof a); listen(l, 64); socklen_t n = sizeof a; getsockname(l, (void *)&a, &n); fflush(stdout);
  pid_t c[3]; for (int k = 0; k < 3; k++) if (!(c[k] = fork())) { close(l); int bad = 0; for (int i = 0; i < 5000; i++) { int s = socket(AF_INET, SOCK_STREAM, 0); if (connect(s, (void *)&a, sizeof a)) bad++; char b; if (i % 3) recv(s, &b, 1, 0); close(s); } _exit(bad > 0); }
  struct sigaction h = {.sa_handler = on}; sigaction(SIGALRM, &h, 0); /* no SA_RESTART: an accept that stands still ends */
  int e = epoll_create1(0); struct epoll_event v = {.events = EPOLLIN, .data.fd = l}; epoll_ctl(e, EPOLL_CTL_ADD, l, &v); int taken = 0, empty = 0;
  while (taken < 15000) { struct epoll_event r; int m = epoll_wait(e, &r, 1, 5000); if (m != 1) { empty++; break; } alarm(5); int s = accept(l, 0, 0); alarm(0); if (s < 0) { late++; break; } taken++; write(s, "x", 1); close(s); }
  T(taken == 15000); T(empty == 0); T(late == 0); for (int k = 0; k < 3; k++) { if (taken < 15000) kill(c[k], SIGKILL); ended("client", c[k]); }
  T(epoll_wait(e, &v, 1, 200) == 0); return 0;
}
