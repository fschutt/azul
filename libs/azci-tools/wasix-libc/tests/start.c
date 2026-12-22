/* fix: 0038 | red: differs
 * A signal that arrives while a child starts its program is not lost: 60 children, killed 0 to 12 ms after fork. */
#include "t.h"
int main(int argc, char **argv) {
  if (argc > 1) { nap(1000); return 9; }
  int lost = 0, other = 0;
  for (int i = 0; i < 60; i++) { fflush(stdout); pid_t p = fork(); if (!p) { char *v[] = {"prog", "x", 0}; execv("./prog", v); _exit(8); } usleep(i * 200); kill(p, SIGTERM); int st = 0; waitpid(p, &st, 0); if (WIFSIGNALED(st) && WTERMSIG(st) == SIGTERM) continue; if (WIFEXITED(st) && WEXITSTATUS(st) == 9) lost++; else other++; }
  printf("%d of 60 lost, %d ended in another way\n", lost, other); return 0;
}
