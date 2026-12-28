// memfd_create gives a file that has no name
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { int m = memfd_create("a", 0); char b[3]; if (m < 0) return no("memfd_create"); if (write(m, "one", 3) != 3 || pread(m, b, 3, 0) != 3 || memcmp(b, "one", 3)) return no("read"); return yes(); }
