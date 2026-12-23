/* Forced into every file of the PostgreSQL build for WASIX (postgresql-wasix/build.sh). */
#ifndef PG_WASIX_COMPAT_H
#define PG_WASIX_COMPAT_H
#define PG_WASIX_BINDIR "/postgresql/bin"
#ifndef __ASSEMBLER__
#include <setjmp.h>
/* setjmp of wasm exceptions saves no signal mask. The server relies on the saved one in its main loops, where the mask is the open one
 * anyway: it throws no error while it holds signals back. */
#undef sigsetjmp
#undef siglongjmp
#define sigsetjmp(env, savemask) setjmp(env)
#define siglongjmp longjmp
#endif
#endif
