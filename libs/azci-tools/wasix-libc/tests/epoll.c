/* fix: 0051 | red: differs
 * epoll hands back the 64 bits of data that epoll_ctl was given; epoll_pwait takes a mask. */
#include <stdint.h>
#include <sys/epoll.h>
#include "t.h"
static volatile int ran;
static void on(int s) { (void)s; ran++; }
int main(void) {
  int p[2], e = epoll_create1(0); pipe(p); write(p[1], "x", 1); uint64_t want[] = {0, 1, 7ULL << 32, 0x123456789abcdef0ULL, UINT64_MAX};
  struct epoll_event a = {.events = EPOLLIN, .data.u64 = 5}, b[4]; R(epoll_ctl(e, EPOLL_CTL_ADD, p[0], &a));
  for (int i = 0; i < 5; i++) { char c; read(p[0], &c, 1); a.data.u64 = want[i]; int r = epoll_ctl(e, EPOLL_CTL_MOD, p[0], &a); write(p[1], "x", 1); memset(b, 0xAA, sizeof b); int n = epoll_wait(e, b, 4, 1000); uint64_t got = b[0].data.u64; printf("%d %d events %x data %llx %s\n", r, n, (unsigned)b[0].events, (unsigned long long)want[i], got == want[i] ? "right" : "WRONG"); fflush(stdout); }
  R(epoll_ctl(e, EPOLL_CTL_ADD, p[0], &a)); R(epoll_wait(e, b, 0, 0)); R(epoll_wait(e, b, -1, 0)); R(epoll_ctl(e, EPOLL_CTL_DEL, p[0], 0)); R(epoll_wait(e, b, 4, 100));
  sigset_t m, none; sigemptyset(&none); sigemptyset(&m); sigaddset(&m, SIGUSR1); struct sigaction h = {.sa_handler = on}; sigaction(SIGUSR1, &h, 0); sigprocmask(SIG_BLOCK, &m, 0); raise(SIGUSR1); alarm(10); R(epoll_pwait(e, b, 4, 5000, &none)); T(ran == 1); double t = seconds(); R(epoll_pwait(e, b, 4, 200, &none)); T(seconds() - t > 0.18);
  return 0;
}
