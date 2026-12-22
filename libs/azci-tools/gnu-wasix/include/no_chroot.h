/* rsync: WASIX has no chroot. A daemon that is told to use one says so and does not start without it. */
#include <errno.h>
static inline int chroot(const char *path) { (void)path; errno = ENOSYS; return -1; }
