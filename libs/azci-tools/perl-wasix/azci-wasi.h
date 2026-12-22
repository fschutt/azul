/* azci-wasi.h: declarations for what the WASIX sysroot leaves out of its headers; build.sh gives it to every compile of perl with -include.
   POSIX.xs calls mknod() when the system has no mkfifo(); a fifo is made by mknod on other systems, and WASIX has neither: it reports ENOSYS. The header
   stdio.h declares ctermid() and libc.a holds no body for it: ctermid() answers the name of the terminal as POSIX defines it, /dev/tty.
   The four-argument select() of perl takes one bit for each descriptor and gives them to select() as they are, but a fd_set of this libc is a list of
   numbers: azci_select_bits() makes one from the other (build.sh puts it into pp_sys.c). Without it IO::Select, prove and HTTP::Tiny see no data. */
#ifndef AZCI_WASI_H
#define AZCI_WASI_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/types.h>
static inline int mknod(const char *path, mode_t mode, dev_t dev) { (void)path; (void)mode; (void)dev; errno = ENOSYS; return -1; }
static inline char *azci_ctermid(char *s) {
  static char name[] = "/dev/tty";
  if (!s) return name;
  strcpy(s, name);
  return s;
}
static inline int azci_select_bits(int bits, void *r, void *w, void *e, struct timeval *wait) {
  unsigned char *of_perl[3] = {(unsigned char *)r, (unsigned char *)w, (unsigned char *)e};
  fd_set sets[3];
  if (bits > FD_SETSIZE) bits = FD_SETSIZE;
  for (int s = 0; s < 3; s++) {
    FD_ZERO(&sets[s]);
    for (int fd = 0; of_perl[s] && fd < bits; fd++)
      if (of_perl[s][fd / 8] >> (fd % 8) & 1) FD_SET(fd, &sets[s]);
  }
  int ready = select(bits, r ? &sets[0] : NULL, w ? &sets[1] : NULL, e ? &sets[2] : NULL, wait);
  for (int s = 0; ready >= 0 && s < 3; s++)
    for (int fd = 0; of_perl[s] && fd < bits; fd++)
      if (!FD_ISSET(fd, &sets[s])) of_perl[s][fd / 8] &= (unsigned char)~(1 << (fd % 8));
  return ready;
}
#undef ctermid
#define ctermid(s) azci_ctermid(s)
#endif
