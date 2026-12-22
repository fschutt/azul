/* fix: 0053 | red: differs | in memory too
 * The times of a file: now, a given time, left alone, on files and folders, by path and by descriptor. */
#include <sys/time.h>
#include <utime.h>
#include "t.h"
static void show(const char *f) { struct stat s; if (lstat(f, &s)) { printf("  %s: %s\n", f, err(errno)); return; } time_t n = time(0); printf("  %s: atime ", f); if (labs(n - s.st_atim.tv_sec) < 5) printf("now"); else printf("%lld.%09ld", (long long)s.st_atim.tv_sec, s.st_atim.tv_nsec); if (labs(n - s.st_mtim.tv_sec) < 5) puts(", mtime now"); else printf(", mtime %lld.%09ld\n", (long long)s.st_mtim.tv_sec, s.st_mtim.tv_nsec); }
int main(void) {
  struct timespec old[2] = {{1700000000, 123456789}, {1600000000, 5}}, now[2] = {{0, UTIME_NOW}, {0, UTIME_NOW}}, only[2] = {{0, UTIME_OMIT}, {1500000000, 0}}, omit[2] = {{0, UTIME_OMIT}, {0, UTIME_OMIT}}, wrong[2] = {{1, 1000000000}, {1, 0}};
  mkdir("dir", 0755); const char *n[] = {"file", "dir"}; int d = open("file", O_CREAT | O_RDWR, 0644); write(d, "x", 1);
  for (int i = 0; i < 2; i++) { const char *f = n[i]; show(f); R(utimensat(AT_FDCWD, f, old, 0)); show(f); R(utimensat(AT_FDCWD, f, only, 0)); show(f); R(utimensat(AT_FDCWD, f, omit, 0)); show(f); R(utimensat(AT_FDCWD, f, 0, 0)); show(f); utimensat(AT_FDCWD, f, old, 0); R(utimensat(AT_FDCWD, f, now, 0)); show(f); utimensat(AT_FDCWD, f, old, 0); R(utime(f, 0)); show(f); struct utimbuf b = {11, 22}; R(utime(f, &b)); show(f); struct timeval v[2] = {{33, 4}, {55, 6}}; R(utimes(f, v)); show(f); R(utimensat(AT_FDCWD, f, wrong, 0)); show(f); }
  R(futimens(d, old)); show("file"); R(futimens(d, now)); show("file"); R(futimens(d, old)); R(futimens(d, 0)); show("file"); R(futimens(d, wrong)); R(futimens(-1, old)); int r = open("dir", O_RDONLY | O_DIRECTORY); R(futimens(r, old)); show("dir");
  int q = open("file", O_RDONLY); R(futimens(q, old)); show("file"); R(utimensat(AT_FDCWD, "missing", old, 0)); R(utimensat(AT_FDCWD, "file", old, 0x4000)); symlink("file", "link"); R(utimensat(AT_FDCWD, "link", only, 0)); show("file");
  return 0;
}
