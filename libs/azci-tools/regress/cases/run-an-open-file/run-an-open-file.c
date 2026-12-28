// fexecve starts the program that is open as a descriptor
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(int n, char **v) { if (n > 1 && !strcmp(v[1], "again")) return yes(); int fd = open("/app/a.wasm", O_RDONLY); if (fd < 0) return no("open"); char *a[] = {"a.wasm", "again", 0}; fexecve(fd, a, environ); return no("fexecve"); }
