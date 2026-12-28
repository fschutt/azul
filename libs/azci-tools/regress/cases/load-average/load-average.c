// getloadavg says how busy the computer is: make -l and ninja -l start fewer commands on a busy one
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

int main(void) { double l[3] = {-1, -1, -1}; int n = getloadavg(l, 3); if (n != 3 || l[0] < 0) return no("getloadavg"); printf("%.2f\n", l[0]); return yes(); }
