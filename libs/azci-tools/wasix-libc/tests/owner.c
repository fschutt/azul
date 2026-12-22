/* fix: 0036, 0046 | red: differs | in memory too
 * chown to the owner a file has already succeeds, to anyone else it is EPERM; the supplementary groups cannot be changed. */
#include <grp.h>
#include "t.h"
int main(void) {
  close(open("f", O_CREAT | O_WRONLY, 0644)); symlink("f", "l"); symlink("nowhere", "dead"); mkdir("d", 0755); int d = open("f", O_RDONLY); struct stat s; stat("f", &s);
  R(chown("f", s.st_uid, s.st_gid)); R(chown("f", -1, -1)); R(chown("f", s.st_uid, -1)); R(chown("f", -1, s.st_gid)); R(fchown(d, s.st_uid, s.st_gid)); R(lchown("l", s.st_uid, s.st_gid)); R(lchown("dead", s.st_uid, -1)); R(chown("d", s.st_uid, s.st_gid));
  R(chown("f", 0, -1)); R(chown("f", 0, 0)); R(chown("f", s.st_uid + 1, -1)); R(fchown(d, 0, 0)); R(lchown("l", 0, 0)); R(chown("d", 0, 0)); R(fchownat(AT_FDCWD, "f", 0, 0, 0));
  R(chown("missing", -1, -1)); R(chown("dead", s.st_uid, -1)); R(fchown(-1, -1, -1)); R(fchownat(AT_FDCWD, "f", -1, -1, 0x4000)); R(chown("/", 1, 1));
  T(stat("f", &s) == 0 && s.st_uid == geteuid() && s.st_gid == getegid());
  gid_t g[2] = {getgid(), 0}; R(setgroups(1, g)); R(setgroups(2, g)); R(setgroups(0, g)); R(getgroups(-1, g)); T(getgroups(0, NULL) >= 0);
  return 0;
}
