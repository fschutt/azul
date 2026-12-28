// mlock keeps a page of memory out of the swap file: OpenSSL holds private keys there
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { static char b[4096]; if (mlock(b, sizeof b)) return no("mlock"); return yes(); }
