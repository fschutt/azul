/* fix: 0039 | red: differs | in memory too
 * statvfs, statfs and the mount table tell what the file system says. */
#include <mntent.h>
#include <sys/statvfs.h>
#include <sys/vfs.h>
#include "t.h"
int main(void) {
  struct statvfs v, w; struct statfs f, g; int d = open(".", O_RDONLY | O_DIRECTORY);
  T(statvfs(".", &v) == 0); T(v.f_blocks > 0); T(v.f_bfree <= v.f_blocks); T(v.f_bavail <= v.f_bfree && v.f_bavail > 0); T(v.f_frsize >= 512); T(v.f_namemax == 255); T((v.f_flag & ST_RDONLY) == 0);
  T(fstatvfs(d, &w) == 0 && w.f_blocks == v.f_blocks && w.f_frsize == v.f_frsize);
  T(statfs(".", &f) == 0 && f.f_blocks > 0 && f.f_bsize > 0 && f.f_namelen == 255); T(f.f_type != 0 && (unsigned long)f.f_type != 0x57415358UL); T(fstatfs(d, &g) == 0 && g.f_type == f.f_type && g.f_blocks == f.f_blocks);
  R(statvfs("missing", &v)); R(statfs("missing/x", &f)); R(fstatvfs(-1, &v)); R(fstatfs(-1, &f));
  FILE *m = setmntent(MOUNTED, "r"); int root = 0, n = 0; struct mntent *e; while (m && (e = getmntent(m))) { n++; root += !strcmp(e->mnt_dir, "/"); } T(m != NULL); T(root >= 1 && n >= 1); if (m) endmntent(m);
  return 0;
}
