/* azci-wasi.h: declarations for what the WASIX sysroot leaves out of its headers; build.sh gives it to every compile of perl with -include.
   POSIX.xs calls pause() on every platform and mknod() when the system has no mkfifo(). A program that waits for a signal in WASIX calls sigsuspend or sleeps;
   a fifo is made by mknod on other systems, and WASIX offers neither: both functions report ENOSYS. The header stdio.h declares ctermid() and libc.a holds no
   body for it: ctermid() answers the name of the terminal as POSIX defines it, /dev/tty.
   flock: sys/file.h declares it and libc.a holds no body; fcntl takes no lock command (F_SETLK is hidden, and any other command gives EINVAL), and the
   engine holds no file locks. Without flock perl dies at the operator ("The flock function is unimplemented"), as autom4te (Autom4te/XFile.pm) does.
   azci_flock checks the descriptor (EBADF) and the operation (EINVAL) and then succeeds WITHOUT holding a lock: two processes that lock one file are
   not kept apart. hints-wasi sets d_flock, so pp_flock calls it. */
#ifndef AZCI_WASI_H
#define AZCI_WASI_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/types.h>
static inline int azci_flock(int fd, int op) {
  struct stat st;
  if (fstat(fd, &st) != 0) return -1;
  switch (op & ~LOCK_NB) {
  case LOCK_SH: case LOCK_EX: case LOCK_UN: return 0;
  default: errno = EINVAL; return -1;
  }
}
#undef flock
#define flock(fd, op) azci_flock(fd, op)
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
