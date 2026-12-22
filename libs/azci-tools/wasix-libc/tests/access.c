/* fix: 0045 | red: differs | in memory too
 * access and faccessat look at the mode and the owner of a file; [ -x f ] asks them. */
#include "t.h"
static void ask(const char *f) {
  char b[9] = "rwx/RWX-"; int m[] = {R_OK, W_OK, X_OK};
  for (int i = 0; i < 3; i++) { if (access(f, m[i])) b[i] = errno == EACCES ? '-' : '?'; if (faccessat(AT_FDCWD, f, m[i], AT_EACCESS)) b[4 + i] = errno == EACCES ? '-' : '?'; }
  b[7] = access(f, F_OK) ? '!' : '+'; printf("%-8s %s\n", f, b);
}
int main(void) {
  const int modes[] = {0644, 0755, 0600, 0400, 0200, 0100, 0000, 0077, 0444, 0111, 0711}; char n[16];
  for (unsigned i = 0; i < sizeof modes / sizeof *modes; i++) { sprintf(n, "f%04o", modes[i]); close(open(n, O_CREAT | O_WRONLY, 0600)); chmod(n, modes[i]); ask(n); }
  mkdir("dir", 0755); ask("dir"); chmod("dir", 0400); ask("dir"); chmod("dir", 0755); symlink("f0755", "toexe"); ask("toexe"); symlink("f0644", "toplain"); ask("toplain");
  R(access("f0600", R_OK | W_OK)); R(access("f0600", R_OK | X_OK)); R(access("missing", F_OK)); R(access("missing", X_OK)); R(access("f0644/x", F_OK)); R(access("f0644", 64)); R(faccessat(AT_FDCWD, "f0644", R_OK, 0x4000));
  int d = open("dir", O_RDONLY | O_DIRECTORY); close(openat(d, "in", O_CREAT | O_WRONLY, 0755)); R(faccessat(d, "in", X_OK, 0)); R(faccessat(d, "in", X_OK, AT_EACCESS)); R(faccessat(d, "no", X_OK, 0));
  R(execl("./f0644", "f0644", (char *)0));
  return 0;
}
