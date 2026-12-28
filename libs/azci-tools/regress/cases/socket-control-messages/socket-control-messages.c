// a datagram arrives with the address that it was sent to (IP_PKTINFO in a control message of recvmsg): DTLS and QUIC of OpenSSL ask for it
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <netinet/in.h>
#include <sys/socket.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { int s = socket(AF_INET, SOCK_DGRAM, 0), one = 1; struct sockaddr_in a = {.sin_family = AF_INET}; socklen_t l = sizeof a; a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  if (bind(s, (void *)&a, sizeof a) || getsockname(s, (void *)&a, &l)) return no("bind"); if (setsockopt(s, IPPROTO_IP, IP_PKTINFO, &one, sizeof one)) return no("IP_PKTINFO");
  if (sendto(s, "x", 1, 0, (void *)&a, sizeof a) != 1) return no("sendto"); char d[4], c[256]; struct iovec v = {d, 4}; struct msghdr m = {.msg_iov = &v, .msg_iovlen = 1, .msg_control = c, .msg_controllen = sizeof c};
  if (recvmsg(s, &m, 0) != 1) return no("recvmsg"); if (!CMSG_FIRSTHDR(&m)) { errno = 0; return no("no control message"); } return yes(); }
