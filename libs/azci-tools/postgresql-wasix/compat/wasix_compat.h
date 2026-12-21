/* Forced into every file of the PostgreSQL build for WASIX (postgresql-wasix/build.sh). */
#ifndef PG_WASIX_COMPAT_H
#define PG_WASIX_COMPAT_H
#define PG_WASIX_BINDIR "/postgresql/bin"
#ifndef __ASSEMBLER__
#include <errno.h>
#include <setjmp.h>
#include <sys/types.h>
#include <unistd.h>
/* WASIX has no signal masks: the sig* forms of setjmp save none */
#undef sigsetjmp
#undef siglongjmp
#define sigsetjmp(env, savemask) setjmp(env)
#define siglongjmp longjmp
#ifndef sigjmp_buf
#define sigjmp_buf jmp_buf
#endif
/* under wasm exceptions the libc has no fork: the postmaster, pg_ctl and pg_dump -j get an error */
static inline pid_t pg_wasix_fork(void) { errno = ENOSYS; return -1; }
#define fork pg_wasix_fork
#endif
#endif
