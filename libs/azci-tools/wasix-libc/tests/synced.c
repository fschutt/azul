/* What a program that wants its bytes on the disk asks for; synced.sh looks on with strace. */
#include "t.h"
static void put(const char *name, int flags, int how) {
  int d = open(name, O_CREAT | O_TRUNC | O_RDWR | flags, 0644); T(d >= 0); T(write(d, "one", 3) == 3); T(pwrite(d, "two", 3, 3) == 3);
  if (how == 1) R(fsync(d)); if (how == 2) R(fdatasync(d)); if (how == 3) { R(fcntl(d, F_SETFL, 0)); T(write(d, "three", 5) == 5); } close(d);
}
int main(void) {
  put("nothing", 0, 0); put("fsync", 0, 1); put("fdatasync", 0, 2); put("o_sync", O_SYNC, 0); put("o_dsync", O_DSYNC, 0); put("o_dsync_setfl", O_DSYNC, 3);
  mkdir("folder", 0755); R(rename("fsync", "folder/moved")); int d = open("folder", O_RDONLY | O_DIRECTORY); T(d >= 0); R(fsync(d)); int p[2]; pipe(p); T(fsync(p[1]) == -1 && errno == EINVAL); T(fsync(99) == -1 && errno == EBADF);
  return 0;
}
