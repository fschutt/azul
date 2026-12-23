/* fix: engine and 0067 | red: differs | with the network
 * A connection made without waiting, watched with epoll and with poll: to a server that answers, to one that takes its time, and to no server. The client
 * and the server are processes of one program (a database server that asks another one, or itself). */
#include <arpa/inet.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include "t.h"
static struct sockaddr_in at(int port) { struct sockaddr_in a = {.sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(INADDR_LOOPBACK)}; return a; }
static int wait_epoll(int s, int events, int ms) { int e = epoll_create1(EPOLL_CLOEXEC); struct epoll_event v = {.events = events | EPOLLERR | EPOLLHUP, .data.fd = s}; epoll_ctl(e, EPOLL_CTL_ADD, s, &v); struct epoll_event r = {0}; int n = epoll_wait(e, &r, 1, ms); close(e); return n < 0 ? -1 : n ? (int)r.events : 0; }
static int wait_poll(int s, int events, int ms) { struct pollfd p = {s, events, 0}; int n = poll(&p, 1, ms); return n < 0 ? -1 : n ? p.revents : 0; }
static void client(const char *what, int port, int (*wait_for)(int, int, int), int in, int out) {
  printf("== %s\n", what); int s = socket(AF_INET, SOCK_STREAM, 0); int one = 1; setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one); fcntl(s, F_SETFL, O_NONBLOCK);
  struct sockaddr_in a = at(port); int r = connect(s, (void *)&a, sizeof a), why = errno; T(r == 0 || why == EINPROGRESS);
  int got = wait_for(s, out, 3000); T(got & out); int e = -1; socklen_t l = sizeof e; getsockopt(s, SOL_SOCKET, SO_ERROR, &e, &l); T(e == 0); if (e) { close(s); return; }
  struct sockaddr_in b; l = sizeof b; R(getsockname(s, (void *)&b, &l)); T(b.sin_port != 0); l = sizeof b; R(getpeername(s, (void *)&b, &l)); T(ntohs(b.sin_port) == port);
  char c[8] = ""; T(recv(s, c, 8, 0) == -1 && errno == EAGAIN); T(send(s, "ask", 3, 0) == 3); T(recv(s, c, 8, 0) == -1 && errno == EAGAIN); got = wait_for(s, in, 3000); T(got & in); R(recv(s, c, 8, 0)); T(!strcmp(c, "answer")); T(recv(s, c, 8, 0) == -1 && errno == EAGAIN);
  /* what arrived while nobody looked is told to an epoll that comes later */
  T(send(s, "two", 3, 0) == 3); nap(400); got = wait_for(s, in, 3000); T(got & in); R(recv(s, c, 8, 0)); T(send(s, "end", 3, 0) == 3); got = wait_for(s, in, 3000); T(got & in); R(recv(s, c, 8, 0)); R(close(s));
}
/* a server like PostgreSQL's: one process takes the connections, a child of its own serves each */
static int server(int *port) {
  int l = socket(AF_INET, SOCK_STREAM, 0); struct sockaddr_in a = at(0); bind(l, (void *)&a, sizeof a); listen(l, 8); socklen_t n = sizeof a; getsockname(l, (void *)&a, &n); *port = ntohs(a.sin_port); fflush(stdout);
  pid_t p = fork(); if (p) { close(l); return p; }
  for (;;) { int c = accept(l, 0, 0); if (!fork()) { close(l); char b[8]; nap(200); recv(c, b, 3, MSG_WAITALL); nap(100); send(c, "answer", 6, 0); recv(c, b, 3, MSG_WAITALL); send(c, "again", 5, 0); recv(c, b, 3, MSG_WAITALL); _exit(0); } close(c); }
}
int main(void) {
  T(sizeof(struct sockaddr_storage) == 128); T(sizeof(struct sockaddr_storage) >= sizeof(struct sockaddr_un)); int port; pid_t s = server(&port); client("epoll", port, wait_epoll, EPOLLIN, EPOLLOUT); client("poll", port, wait_poll, POLLIN, POLLOUT);
  CHILD("a child asks", client("epoll", port, wait_epoll, EPOLLIN, EPOLLOUT));
  kill(s, SIGKILL); waitpid(s, 0, 0); int f = socket(AF_INET, SOCK_STREAM, 0); struct sockaddr_in a = at(port); fcntl(f, F_SETFL, O_NONBLOCK); int r = connect(f, (void *)&a, sizeof a), why = errno; T(r == -1 && (why == EINPROGRESS || why == ECONNREFUSED));
  if (why == EINPROGRESS) { int got = wait_epoll(f, EPOLLOUT, 3000); T(got != 0); int e = 0; socklen_t l = sizeof e; getsockopt(f, SOL_SOCKET, SO_ERROR, &e, &l); T(e == ECONNREFUSED); }
  return 0;
}
