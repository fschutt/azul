// a program makes a terminal of its own (posix_openpt), and what is written to one side is read at the other
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <fcntl.h>
#include <stdlib.h>
#include <termios.h>
#include <unistd.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { int m = posix_openpt(O_RDWR | O_NOCTTY); if (m < 0) return no("posix_openpt"); if (grantpt(m) || unlockpt(m)) return no("unlockpt"); char *n = ptsname(m); if (!n) return no("ptsname"); int s = open(n, O_RDWR | O_NOCTTY); if (s < 0) return no("open the other side");
  if (!isatty(s)) return no("isatty"); char b[4]; if (write(s, "x", 1) != 1 || read(m, b, 1) != 1) return no("read"); return yes(); }
