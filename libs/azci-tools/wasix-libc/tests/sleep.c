/* fix: 0043, 0056 | red: differs
 * clock_nanosleep: EINTR with the time left, an absolute time on each clock, short selects. */
#include <sys/select.h>
#include "t.h"
static void on(int s) { (void)s; }
static void until(clockid_t c, const char *n, long ms) { struct timespec t; clock_gettime(c, &t); t.tv_nsec += ms % 1000 * 1000000; t.tv_sec += ms / 1000 + t.tv_nsec / 1000000000; t.tv_nsec %= 1000000000; if (t.tv_nsec < 0) { t.tv_nsec += 1000000000; t.tv_sec--; } double a = seconds(); int r = clock_nanosleep(c, TIMER_ABSTIME, &t, 0); a = seconds() - a; printf("until %s + %ld ms: %s, %s\n", n, ms, r ? err(r) : "0", ms < 0 ? (a < 0.2 ? "at once" : "LATE") : (a > ms / 1000.0 - 0.02 && a < ms / 1000.0 + 1 ? "in time" : "WRONG TIME")); fflush(stdout); }
int main(void) {
  alarm(20); until(CLOCK_MONOTONIC, "monotonic", 300); until(CLOCK_MONOTONIC, "monotonic", -300); until(CLOCK_REALTIME, "realtime", 300); until(CLOCK_REALTIME, "realtime", -5000); alarm(0);
  struct sigaction a = {.sa_handler = on}; sigaction(SIGUSR1, &a, 0); fflush(stdout); pid_t me = getpid(), p = fork(); if (!p) { nap(200); kill(me, SIGUSR1); _exit(0); }
  struct timespec t = {2, 0}, l = {0, 0}; int r = clock_nanosleep(CLOCK_MONOTONIC, 0, &t, &l); printf("interrupted: %s, left %s\n", r ? err(r) : "0", l.tv_sec == 1 && l.tv_nsec > 400000000 ? "1.x s" : "WRONG"); ended("helper", p);
  fflush(stdout); p = fork(); if (!p) { nap(200); kill(me, SIGUSR1); _exit(0); } r = sleep(4); printf("sleep(4) interrupted leaves %d\n", r == 3 || r == 4 ? 3 : r); ended("helper", p);
  t.tv_nsec = 1000000000; R(nanosleep(&t, 0)); t.tv_nsec = -1; R(nanosleep(&t, 0)); t.tv_sec = -1; t.tv_nsec = 0; R(nanosleep(&t, 0)); t.tv_sec = 0; R(nanosleep(&t, 0));
  double s = seconds(); struct timeval v = {0, 300000}; R(select(0, 0, 0, 0, &v)); T(seconds() - s > 0.28); s = seconds(); v.tv_usec = 0; R(select(0, 0, 0, 0, &v)); T(seconds() - s < 0.2); s = seconds(); R(poll(0, 0, 300)); T(seconds() - s > 0.28); R(poll(0, 0, 0));
  return 0;
}
