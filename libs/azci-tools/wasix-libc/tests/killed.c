/* fix: engine | red: differs | with the network
 * When waitpid tells of the end of a killed server, its port is free and its pipes are closed: a script that kills a server and starts it again
 * relies on it. Two hundred servers that wait in accept, and in read. */
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include "t.h"
int main(void) {
  int refused = 0, bound = 0, ended_pipes = 0;
  for (int i = 0; i < 200; i++) {
    int l = socket(AF_INET, SOCK_STREAM, 0); struct sockaddr_in a = {.sin_family = AF_INET, .sin_addr.s_addr = htonl(INADDR_LOOPBACK)}; bind(l, (void *)&a, sizeof a); listen(l, 8); socklen_t n = sizeof a; getsockname(l, (void *)&a, &n);
    int p[2], q[2]; pipe(p); pipe(q); pid_t c = fork();
    if (!c) { close(p[0]); close(q[1]); write(p[1], "r", 1); char b; if (i % 2) accept(l, 0, 0); else read(q[0], &b, 1); _exit(0); }
    close(l); close(p[1]); close(q[0]); char b; read(p[0], &b, 1); if (i % 4 > 1) nap(3); kill(c, SIGKILL); waitpid(c, 0, 0);
    int f = socket(AF_INET, SOCK_STREAM, 0); refused += connect(f, (void *)&a, sizeof a) == -1 && errno == ECONNREFUSED; close(f);
    l = socket(AF_INET, SOCK_STREAM, 0); bound += bind(l, (void *)&a, sizeof a) == 0 && listen(l, 8) == 0; close(l);
    fcntl(p[0], F_SETFL, O_NONBLOCK); ended_pipes += read(p[0], &b, 1) == 0; close(p[0]); close(q[1]);
  }
  T(refused == 200); T(bound == 200); T(ended_pipes == 200); return 0;
}
