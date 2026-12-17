/* azci-wasi.h: declarations for what the WASIX sysroot leaves out of its headers; build.sh gives it to every compile of perl with -include.
   POSIX.xs calls pause() on every platform and mknod() when the system has no mkfifo(). A program that waits for a signal in WASIX calls sigsuspend or sleeps;
   a fifo is made by mknod on other systems, and WASIX offers neither: both functions report ENOSYS. The header stdio.h declares ctermid() and libc.a holds no
   body for it: ctermid() answers the name of the terminal as POSIX defines it, /dev/tty. */
#ifndef AZCI_WASI_H
#define AZCI_WASI_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
static inline int pause(void) { errno = ENOSYS; return -1; }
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
