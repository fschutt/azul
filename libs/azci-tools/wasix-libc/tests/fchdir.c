/* fix: 0048 | red: differs | in memory too
 * fchdir: into a folder and back, for relative paths, getcwd and children. */
#include "t.h"
int main(void) {
  char a[4096], b[4096]; getcwd(a, sizeof a); mkdir("d", 0755); mkdir("d/e", 0755); close(open("d/e/in", O_CREAT | O_WRONLY, 0644)); close(open("f", O_CREAT | O_WRONLY, 0644));
  int here = open(".", O_RDONLY | O_DIRECTORY), d = open("d/e", O_RDONLY | O_DIRECTORY), f = open("f", O_RDONLY), root = open("/", O_RDONLY | O_DIRECTORY);
  R(fchdir(d)); T(access("in", F_OK) == 0); T(getcwd(b, sizeof b) && !strncmp(a, b, strlen(a)) && !strcmp(b + strlen(b) - 4, "/d/e")); CHILD("child", T(access("in", F_OK) == 0)); R(chdir("..")); T(access("e/in", F_OK) == 0);
  R(fchdir(root)); T(getcwd(b, sizeof b) && !strcmp(b, "/")); R(fchdir(here)); T(getcwd(b, sizeof b) && !strcmp(a, b)); T(access("d/e/in", F_OK) == 0); R(fchdir(f)); R(fchdir(-1)); R(fchdir(987)); T(getcwd(b, sizeof b) && !strcmp(a, b));
  return 0;
}
