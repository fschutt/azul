/* fix: 0060 | red: differs
 * Hard links, symbolic links and new names, with the names relative to the folder, to a descriptor, and whole. */
#include <sys/stat.h>
#include "t.h"
static char at[4096];
static const char *whole(const char *n) { static char b[2][4200]; static int i; i ^= 1; snprintf(b[i], sizeof b[i], "%s/%s", at, n); return b[i]; }
static void links(const char *n) { struct stat s; if (lstat(n, &s)) printf("  %s: %s\n", n, err(errno)); else printf("  %s: %d links, %d bytes\n", n, (int)s.st_nlink, (int)s.st_size); }
static void gives(const char *n) { char b[64]; ssize_t c = readlink(n, b, sizeof b); if (c < 0) printf("  %s: %s\n", n, err(errno)); else printf("  %s -> %.*s\n", n, (int)c, b); }
int main(void) {
  getcwd(at, sizeof at); mkdir("dir", 0755); int f = open("a", O_CREAT | O_WRONLY, 0644), d = open("dir", O_RDONLY | O_DIRECTORY), o = open(".", O_RDONLY | O_DIRECTORY); write(f, "text", 4); close(f);
  R(link("a", "b")); links("b"); R(linkat(AT_FDCWD, "a", AT_FDCWD, "c", 0)); links("c"); R(linkat(AT_FDCWD, "a", d, "d", 0)); links("dir/d"); R(linkat(d, "d", AT_FDCWD, "e", 0)); links("e"); R(linkat(d, "d", o, "f", 0)); links("f");
  R(linkat(AT_FDCWD, whole("a"), AT_FDCWD, "g", 0)); links("g"); R(linkat(AT_FDCWD, "a", AT_FDCWD, whole("h"), 0)); links("h"); R(linkat(d, whole("a"), d, whole("i"), 0)); links("i"); R(linkat(AT_FDCWD, "a", AT_FDCWD, "b", 0)); R(linkat(AT_FDCWD, "missing", AT_FDCWD, "j", 0)); links("a");
  R(symlink("a", "s")); gives("s"); R(symlinkat("../a", d, "s")); gives("dir/s"); R(linkat(AT_FDCWD, "s", AT_FDCWD, "t", 0)); gives("t"); R(linkat(AT_FDCWD, "s", AT_FDCWD, "u", AT_SYMLINK_FOLLOW)); links("u");
  R(rename("b", "bb")); links("bb"); R(renameat(AT_FDCWD, "c", AT_FDCWD, "cc")); links("cc"); links("c"); R(renameat(AT_FDCWD, "cc", d, "c")); links("dir/c"); R(renameat(d, "c", AT_FDCWD, "c")); links("c");
  return 0;
}
