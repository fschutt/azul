// a signal handler with SA_ONSTACK runs on the stack that sigaltstack named: a program tells the end of its stack that way
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <signal.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

static char *volatile low, *volatile high; static volatile int on; static void h(int s) { char c; on = &c >= low && &c < high; }
int main(void) { static char st[65536]; stack_t s = {.ss_sp = st, .ss_size = sizeof st}; low = st; high = st + sizeof st; if (sigaltstack(&s, 0)) return no("sigaltstack");
  struct sigaction a = {.sa_handler = h, .sa_flags = SA_ONSTACK}; sigaction(SIGUSR1, &a, 0); raise(SIGUSR1); if (!on) { errno = 0; return no("the handler ran on the ordinary stack"); } return yes(); }
