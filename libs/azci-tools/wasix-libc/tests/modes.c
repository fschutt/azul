/* fix: 0035 | red: differs | in memory too
 * The mode, owner and type of a file: open, creat, mkdir, fopen with the umask, chmod, fchmod, fchmodat, stat; the ids of the process. */
#include "t.h"
static void mode(const char *f) { struct stat s; if (lstat(f, &s)) printf("  %s: %s\n", f, err(errno)); else printf("  %s: type %o mode %04o owner %s\n", f, (unsigned)(s.st_mode & S_IFMT), (unsigned)(s.st_mode & 07777), s.st_uid == geteuid() ? "me" : "other"); }
static void make(const char *f, int m) { int d = open(f, O_CREAT | O_EXCL | O_WRONLY, m); if (d < 0) printf("open %s: %s\n", f, err(errno)); else close(d); mode(f); }
static void all(void) {
  umask(022); make("a600", 0600); make("a755", 0755); make("a666", 0666); make("a000", 0); make("a444", 0444);
  R(mkdir("d700", 0700)); mode("d700"); R(mkdir("d1777", 01777)); mode("d1777");
  R(umask(077)); make("u666", 0666); R(mkdir("u777", 0777)); mode("u777"); FILE *f = fopen("ufopen", "w"); fclose(f); mode("ufopen"); R(umask(0));
  make("n777", 0777); f = fopen("nfopen", "w"); fclose(f); mode("nfopen"); umask(022);
  make("exists", 0600); int d = open("exists", O_CREAT | O_WRONLY, 0777); close(d); mode("exists");
  R(chmod("a600", 0751)); mode("a600"); R(chmod("a600", 0)); mode("a600"); R(chmod("a600", 0644)); mode("a600"); R(chmod("d700", 0500)); mode("d700"); R(chmod("d700", 0755));
  d = open("a755", O_RDONLY); R(fchmod(d, 0711)); mode("a755"); struct stat s; T(fstat(d, &s) == 0 && (s.st_mode & 07777) == 0711); close(d);
  d = open("d700", O_RDONLY | O_DIRECTORY); R(fchmod(d, 0711)); mode("d700"); close(d);
  symlink("a666", "link"); mode("link"); R(chmod("link", 0640)); mode("a666"); R(fchmodat(AT_FDCWD, "link", 0600, AT_SYMLINK_NOFOLLOW)); mode("a666");
  R(chmod("missing", 0600)); R(fchmod(-1, 0600)); R(chmod("a666/x", 0600)); R(rename("a666", "moved")); mode("moved");
}
int main(int argc, char **argv) {
  if (argc > 1 && chdir(argv[1])) return 9;
  all();
  struct stat s; int p[2]; T(pipe(p) == 0 && fstat(p[0], &s) == 0 && S_ISFIFO(s.st_mode) && !S_ISCHR(s.st_mode)); T(fstat(p[1], &s) == 0 && S_ISFIFO(s.st_mode));
  T(stat("/", &s) == 0 && S_ISDIR(s.st_mode)); T(getuid() == geteuid()); T(getgid() == getegid()); T(getuid() != 0);
  R(setuid(getuid())); R(setgid(getgid())); R(setuid(0)); R(setgid(0)); R(seteuid(4321)); R(setegid(4321)); R(setreuid(4321, -1)); R(setresuid(-1, -1, 4321)); R(setuid(-1));
  uid_t a, b, c; T(getresuid(&a, &b, &c) == 0 && a == getuid() && b == geteuid() && c == a);
  return 0;
}
