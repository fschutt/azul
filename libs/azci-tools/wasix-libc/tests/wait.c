/* fix: 0044 | red: differs
 * waitpid without a status, wait4 and wait3 with the right error, WNOHANG. */
#include <sys/resource.h>
#include "t.h"
int main(void) {
  int st; struct rusage u; memset(&u, 0, sizeof u); fflush(stdout); *(volatile int *)&st = 77;
  pid_t p = fork(); if (!p) _exit(3); T(waitpid(p, NULL, 0) == p); R(waitpid(p, NULL, 0)); R(waitpid(-1, NULL, 0)); R(waitpid(-1, NULL, WNOHANG)); R(wait4(-1, &st, 0, &u)); R(wait3(&st, 0, &u)); R(wait(&st)); R(waitpid(999999, &st, 0));
  p = fork(); if (!p) _exit(4); T(wait(NULL) == p); p = fork(); if (!p) { nap(300); _exit(5); } R(waitpid(p, &st, WNOHANG)); R(waitpid(-1, &st, WNOHANG)); T(wait4(p, &st, 0, &u) == p && WIFEXITED(st) && WEXITSTATUS(st) == 5);
  p = fork(); if (!p) _exit(6); nap(200); T(waitpid(-1, &st, WNOHANG) == p && WEXITSTATUS(st) == 6);
  return 0;
}
