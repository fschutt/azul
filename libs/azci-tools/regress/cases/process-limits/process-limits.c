// setrlimit lowers a limit of the process, and getrlimit reads the new one; getrusage answers
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/resource.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { struct rlimit r; if (getrlimit(RLIMIT_NOFILE, &r)) return no("getrlimit"); r.rlim_cur = 64; if (setrlimit(RLIMIT_NOFILE, &r)) return no("setrlimit"); getrlimit(RLIMIT_NOFILE, &r); if (r.rlim_cur != 64) { errno = 0; return no("the limit did not change"); }
  struct rusage u; if (getrusage(RUSAGE_SELF, &u)) return no("getrusage"); return yes(); }
