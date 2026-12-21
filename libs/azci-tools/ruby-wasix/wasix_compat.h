/* Forced into every file of Ruby for WASIX (ruby-wasix/build.sh). */
#ifndef RUBY_WASIX_COMPAT_H
#define RUBY_WASIX_COMPAT_H
#define RUBY_WASIX 1
#define RUBY_WASIX_MAIN_STACK (16 * 1024 * 1024)
#define USE_MN_THREADS 0
/* a socket tries the addresses of a host one after the other: the parallel way needs the fd sets of Linux */
#define FAST_FALLBACK_INIT_INETSOCK_IMPL 0
#ifndef __ASSEMBLER__
#ifndef _GNU_SOURCE
#define _GNU_SOURCE 1 /* unistd.h declares vfork */
#endif
#include <errno.h>
#include <poll.h>
#include <sys/types.h>
#include <unistd.h>
/* the libc defines POLLPRI as POLLIN: Ruby would wait for "readable" and "exceptional" at once, and select() refuses the second (ENOSYS) */
#undef POLLPRI
/* under wasm exceptions the libc has vfork (Process.spawn, system, backticks) and no fork: Kernel#fork raises Errno::ENOSYS */
static inline pid_t rb_wasix_fork(void) { errno = ENOSYS; return -1; }
#define fork rb_wasix_fork
#endif
#endif
