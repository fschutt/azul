/* fix: 0047 | red: differs | in memory too
 * getcwd ends its text, says ERANGE when there is no room for the end, allocates what it needs; relative paths below a long folder name. */
#include "t.h"
int main(void) {
  char ok[4096], junk[4096]; if (!getcwd(ok, sizeof ok)) return 2; size_t n = strlen(ok); int bad = 0;
  for (int i = 0; i < 64; i++) { void *p[8]; for (int k = 0; k < 8; k++) { p[k] = malloc(i + k + 1); memset(p[k], 'Z', i + k + 1); } for (int k = 0; k < 8; k++) free(p[k]); char *c = getcwd(NULL, 0); bad += !c || strcmp(c, ok); free(c); }
  printf("%d of 64 are wrong\n", bad); char *c = getcwd(NULL, 4096); T(c && !strcmp(c, ok)); free(c);
  memset(junk, 'Z', sizeof junk); T(getcwd(junk, n + 1) == junk && !strcmp(junk, ok) && junk[n + 1] == 'Z'); memset(junk, 'Z', sizeof junk); T(getcwd(junk, n) == NULL && errno == ERANGE && junk[n] == 'Z'); T(getcwd(junk, 1) == NULL && errno == ERANGE); T(getcwd(junk, 0) == NULL && errno == EINVAL);
  char part[121]; memset(part, 'p', 120); part[120] = 0; for (int i = 0; i < 4; i++) { mkdir(part, 0755); if (chdir(part)) printf("chdir %d: %s\n", i, err(errno)); }
  c = getcwd(NULL, 0); T(c && strlen(c) == n + 4 * 121); free(c); T(open("here", O_CREAT | O_WRONLY, 0644) >= 0); T(access("here", F_OK) == 0); fflush(stdout);
  pid_t p = fork(); if (!p) { struct stat s; _exit(stat("here", &s) == 0 ? 0 : 1); } ended("the child sees the file", p);
  R(chdir("missing")); T(access("here", F_OK) == 0); R(chdir("here")); T(access("here", F_OK) == 0); R(chdir("../../../..")); c = getcwd(NULL, 0); T(c && !strcmp(c, ok));
  return 0;
}
