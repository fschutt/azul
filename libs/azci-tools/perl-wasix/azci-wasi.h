/* azci-wasi.h: declarations for what the WASIX sysroot leaves out of its headers; build.sh gives it to every compile of perl with -include.
   POSIX.xs calls mknod() when the system has no mkfifo(); a fifo is made by mknod on other systems, and WASIX has neither: it reports ENOSYS. The header
   stdio.h declares ctermid() and libc.a holds no body for it: ctermid() answers the name of the terminal as POSIX defines it, /dev/tty. */
#ifndef AZCI_WASI_H
#define AZCI_WASI_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
static inline int mknod(const char *path, mode_t mode, dev_t dev) { (void)path; (void)mode; (void)dev; errno = ENOSYS; return -1; }
static inline char *azci_ctermid(char *s) {
  static char name[] = "/dev/tty";
  if (!s) return name;
  strcpy(s, name);
  return s;
}
#undef ctermid
#define ctermid(s) azci_ctermid(s)
#endif
