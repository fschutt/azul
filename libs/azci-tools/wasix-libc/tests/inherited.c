/* fix: 0061 0062 | red: differs
 * What a program that is started has from the one before: the umask, also with posix_spawn, and its own name in front of a message. */
#include <spawn.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include "t.h"
extern char **environ;
extern void warnx(const char *, ...);
static void made(const char *n) { struct stat s; mkdir(n, 0777); if (stat(n, &s)) printf("  %s: %s\n", n, strerror(errno)); else printf("  %s: %o\n", n, (unsigned)s.st_mode & 07777); rmdir(n); }
int main(int argc, char **argv) {
  if (argc > 1) { printf("%s: umask %o\n", argv[1], (unsigned)umask(0)); umask(strtol(argv[2], 0, 8)); made(argv[1]); fflush(stdout); dup2(1, 2); warnx("a message"); return 0; }
  made("first"); umask(027); made("own"); fflush(stdout);
  if (!fork()) { umask(070); execl("./prog", "/some/where/prog", "exec", "070", (char *)0); _exit(9); }
  int s; wait(&s); pid_t p; char *a[] = {"prog", "spawn", "007", 0};
  R(posix_spawn(&p, "./prog", 0, 0, a, environ)); waitpid(p, &s, 0); printf("umask %o\n", (unsigned)umask(022));
  return 0;
}
