/* Forced into every file of the PostgreSQL build for WASIX (postgresql-wasix/build.sh). */
#ifndef PG_WASIX_COMPAT_H
#define PG_WASIX_COMPAT_H
#define PG_WASIX_BINDIR "/postgresql/bin"
#ifndef __ASSEMBLER__
#include <setjmp.h>
/* setjmp of wasm exceptions saves no signal mask; PostgreSQL sets its mask itself where it catches an error */
#undef sigsetjmp
#undef siglongjmp
#define sigsetjmp(env, savemask) setjmp(env)
#define siglongjmp longjmp
#endif
#endif
