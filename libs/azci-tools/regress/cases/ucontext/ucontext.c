// makecontext and swapcontext run a function on a stack of its own
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <ucontext.h>
static int no(const char *what) { printf("no: %s: %s\n", what, strerror(errno)); return 1; }
static int yes(void) { puts("works"); return 0; }

static ucontext_t m, c; static int ran; static void f(void) { ran = 1; }
int main(void) { static char st[65536]; if (getcontext(&c)) return no("getcontext"); c.uc_stack.ss_sp = st; c.uc_stack.ss_size = sizeof st; c.uc_link = &m; makecontext(&c, f, 0); if (swapcontext(&m, &c)) return no("swapcontext"); return ran ? yes() : no("makecontext"); }
