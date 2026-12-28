// a program stores a named attribute on a file and reads it back (setxattr): access lists, SELinux labels and capabilities of a file are kept that way
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <fcntl.h>
#include <sys/xattr.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { char b[8]; int fd = open("/app/x", O_CREAT | O_RDWR, 0644); if (fd < 0) return no("open");
  if (setxattr("/app/x", "user.a", "one", 3, 0)) return no("setxattr"); if (getxattr("/app/x", "user.a", b, 8) != 3) return no("getxattr"); return yes(); }
