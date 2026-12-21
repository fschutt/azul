/* dlopen and friends of postgresql-wasix/shim.c: the libraries that initdb asks for are linked into the server */
#ifndef PG_WASIX_DLFCN_H
#define PG_WASIX_DLFCN_H
#define RTLD_LAZY 1
#define RTLD_NOW 2
#define RTLD_GLOBAL 256
#define RTLD_LOCAL 0
#define dlopen pg_wasix_dlopen
#define dlsym pg_wasix_dlsym
#define dlclose pg_wasix_dlclose
#define dlerror pg_wasix_dlerror
void *dlopen(const char *file, int mode);
void *dlsym(void *handle, const char *name);
int dlclose(void *handle);
char *dlerror(void);
#endif
