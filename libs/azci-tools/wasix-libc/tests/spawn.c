/* fix: 0055 | red: differs
 * posix_spawn: a program that is not there, one without the x bit, an open action onto a descriptor in use, an access mode of 0. */
#include <spawn.h>
#include "t.h"
extern char **environ;
static void go(const char *w, const char *f, posix_spawn_file_actions_t *a, char *const *v, int path) { pid_t p = 0; int e = (path ? posix_spawnp : posix_spawn)(&p, f, a, 0, v, environ); if (e) { printf("%s: %s\n", w, err(e)); fflush(stdout); } else ended(w, p); }
int main(int argc, char **argv) {
  if (argc > 1) { char b[8] = ""; int n = read(0, b, 7); return n == 4 && !memcmp(b, "text", 4) ? 0 : 1; }
  int d = open("in", O_CREAT | O_WRONLY, 0644); write(d, "text", 4); close(d); char *v[] = {"prog", "child", 0}; go("missing", "/no/such/program", 0, v, 0); go("missing in PATH", "no-such-program", 0, v, 1); go("no x bit", "./in", 0, v, 0); R(waitpid(-1, 0, WNOHANG));
  posix_spawn_file_actions_t a; posix_spawn_file_actions_init(&a); posix_spawn_file_actions_addopen(&a, 0, "in", O_RDONLY, 0); go("open onto 0", "./prog", &a, v, 0); posix_spawn_file_actions_t b; posix_spawn_file_actions_init(&b); posix_spawn_file_actions_addopen(&b, 0, "in", 0, 0); go("open onto 0, access mode 0", "./prog", &b, v, 0);
  posix_spawn_file_actions_t c; posix_spawn_file_actions_init(&c); posix_spawn_file_actions_addopen(&c, 0, "missing", O_RDONLY, 0); go("open of a missing file", "./prog", &c, v, 0); R(waitpid(-1, 0, 0));
  R(execv("/no/such/program", v)); R(execvp("no-such-program", v)); R(execv("./in", v));
  return 0;
}
