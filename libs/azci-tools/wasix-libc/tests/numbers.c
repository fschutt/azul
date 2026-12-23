/* fix: 0052 | red: differs
 * A signal number that is none is EINVAL; it is not cut to one byte (257 was SIGHUP, 256 was 0). */
#include <pthread.h>
#include "t.h"
int main(void) {
  signal(SIGHUP, SIG_IGN); pid_t me = getpid(); R(kill(me, 257)); R(kill(me, 256)); R(kill(me, 65)); R(kill(me, -1)); R(kill(me, 0)); R(raise(257)); R(raise(-1)); R(raise(1000)); T(pthread_kill(pthread_self(), 257) == EINVAL); T(pthread_kill(pthread_self(), 0) == 0);
  fflush(stdout); pid_t p = fork(); if (!p) { nap(400); _exit(0); } R(kill(p, 257)); ended("a child that got 257", p);
  return 0;
}
