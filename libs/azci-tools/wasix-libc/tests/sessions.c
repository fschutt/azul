/* fix: 0041 | red: differs
 * Sessions and process groups: getpgid, setpgid, setsid, getsid, kill to a group, posix_spawn into a group. */
#include <spawn.h>
#include "t.h"
extern char **environ;
int main(int argc, char **argv) {
  if (argc > 1) { pid_t want = atoi(argv[2]); return argv[1][0] == 's' ? (getsid(0) == getpid() && getpgrp() == getpid() ? 0 : 1) : (getpgrp() == (want ? want : getpid()) ? 0 : 1); }
  T(getpgrp() == getpgid(0)); T(getpgid(getpid()) == getpgrp()); T(getsid(0) > 0); R(getpgid(999999)); R(getsid(999999)); R(setpgid(0, -5)); R(setpgid(999999, 0)); R(kill(999999, 0)); R(kill(getpid(), 0));
  CHILD("child", T(getpgrp() == getpgid(getppid())); T(getpgrp() != getpid()); T(setsid() == getpid()); T(getsid(0) == getpid() && getpgrp() == getpid()); R(setsid()));
  CHILD("own group", R(setpgid(0, 0)); T(getpgrp() == getpid()); T(getsid(0) != getpid()));
  /* a group of two ends with one kill, the caller lives */
  int p[2]; pipe(p); fflush(stdout); pid_t g = fork(); if (!g) { setsid(); pid_t k = fork(); if (!k) for (;;) nap(1000); write(p[1], &k, sizeof k); for (;;) nap(1000); }
  pid_t k = 0; read(p[0], &k, sizeof k); T(getpgid(k) == g); R(kill(-g, 0)); R(killpg(g, SIGTERM)); ended("leader", g); nap(200); T(kill(k, 0) == -1 && errno == ESRCH); R(kill(-g, 0)); signal(SIGTERM, SIG_IGN); R(kill(-999999, SIGTERM)); R(kill(0, SIGTERM)); signal(SIGTERM, SIG_DFL);
  const char *what[] = {"spawn into a new group", "spawn into a session"}; short flags[] = {POSIX_SPAWN_SETPGROUP, POSIX_SPAWN_SETSID};
  for (int i = 0; i < 2; i++) { posix_spawnattr_t a; posix_spawnattr_init(&a); posix_spawnattr_setflags(&a, flags[i]); posix_spawnattr_setpgroup(&a, 0); char *v[] = {"prog", i ? "s" : "g", "0", 0}; pid_t c = 0; int e = posix_spawn(&c, "./prog", 0, &a, v, environ); if (e) printf("%s: %s\n", what[i], err(e)); else ended(what[i], c); }
  return 0;
}
