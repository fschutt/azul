/* Linked into the PostgreSQL server for WASIX (build.sh).
 * 1. System V shared memory inside one process: the server runs in single-user mode only.
 * 2. dlopen of the two libraries that initdb asks for: plpgsql and dict_snowball are linked into the server, and lib/ holds an empty file for each,
 *    because the server looks for the file first. */
#include "postgres.h"
#include "fmgr.h"

#include <dlfcn.h>
#include <sys/mman.h>
#include <sys/shm.h>

#define SHIM_SEGMENTS 64
static struct seg { bool used; bool removed; key_t key; void *addr; struct shmid_ds ds; } segs[SHIM_SEGMENTS];

static struct seg *
seg_of(int id)
{
	if (id < 1 || id > SHIM_SEGMENTS || !segs[id - 1].used)
	{
		errno = EINVAL;
		return NULL;
	}
	return &segs[id - 1];
}

int
shmget(key_t key, size_t size, int flg)
{
	if (key != IPC_PRIVATE)
		for (int i = 0; i < SHIM_SEGMENTS; i++)
			if (segs[i].used && !segs[i].removed && segs[i].key == key)
			{
				if ((flg & IPC_CREAT) && (flg & IPC_EXCL))
				{
					errno = EEXIST;
					return -1;
				}
				return i + 1;
			}
	if (!(flg & IPC_CREAT))
	{
		errno = ENOENT;
		return -1;
	}
	for (int i = 0; i < SHIM_SEGMENTS; i++)
		if (!segs[i].used)
		{
			void	   *p = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);

			if (p == MAP_FAILED)
			{
				errno = ENOMEM;
				return -1;
			}
			memset(&segs[i], 0, sizeof segs[i]);
			segs[i].used = true;
			segs[i].key = key;
			segs[i].addr = p;
			segs[i].ds.shm_segsz = size;
			segs[i].ds.shm_cpid = getpid();
			return i + 1;
		}
	errno = ENOSPC;
	return -1;
}

void *
shmat(int id, const void *addr, int flg)
{
	struct seg *s = seg_of(id);

	if (!s)
		return (void *) -1;
	s->ds.shm_nattch++;
	return s->addr;
}

int
shmdt(const void *addr)
{
	for (int i = 0; i < SHIM_SEGMENTS; i++)
		if (segs[i].used && segs[i].addr == addr)
		{
			if (segs[i].ds.shm_nattch > 0)
				segs[i].ds.shm_nattch--;
			return 0;
		}
	errno = EINVAL;
	return -1;
}

int
shmctl(int id, int cmd, struct shmid_ds *buf)
{
	struct seg *s = seg_of(id);

	if (!s)
		return -1;
	if (cmd == IPC_STAT && buf)
		*buf = s->ds;
	else if (cmd == IPC_RMID)
		s->removed = true;
	return 0;
}

typedef const Pg_magic_struct *(*magic_fn) (void);

#define FN(name) extern Datum name(PG_FUNCTION_ARGS); extern const Pg_finfo_record *CppConcat(pg_finfo_, name) (void)
#define ROW(name) {#name, (void *) name}, {"pg_finfo_" #name, (void *) CppConcat(pg_finfo_, name)}

FN(plpgsql_call_handler);
FN(plpgsql_inline_handler);
FN(plpgsql_validator);
FN(dsnowball_init);
FN(dsnowball_lexize);
extern const Pg_magic_struct *plpgsql_Pg_magic_func(void);
extern const Pg_magic_struct *snowball_Pg_magic_func(void);
extern void plpgsql_PG_init(void);

struct sym { const char *name; void *addr; };
static const struct sym plpgsql_syms[] = {
	{"Pg_magic_func", (void *) plpgsql_Pg_magic_func}, {"_PG_init", (void *) plpgsql_PG_init},
	ROW(plpgsql_call_handler), ROW(plpgsql_inline_handler), ROW(plpgsql_validator), {NULL, NULL}};
static const struct sym snowball_syms[] = {
	{"Pg_magic_func", (void *) snowball_Pg_magic_func}, ROW(dsnowball_init), ROW(dsnowball_lexize), {NULL, NULL}};
static const struct lib { const char *file; const struct sym *syms; } libs[] = {
	{"plpgsql.so", plpgsql_syms}, {"dict_snowball.so", snowball_syms}, {NULL, NULL}};
static bool failed = false;

void *
dlopen(const char *file, int mode)
{
	const char *base = strrchr(file, '/') ? strrchr(file, '/') + 1 : file;

	for (const struct lib *l = libs; l->file; l++)
		if (strcmp(l->file, base) == 0)
			return (void *) l;
	failed = true;
	return NULL;
}

void *
dlsym(void *handle, const char *name)
{
	for (const struct sym *s = ((const struct lib *) handle)->syms; s->name; s++)
		if (strcmp(s->name, name) == 0)
			return s->addr;
	return NULL;
}

int
dlclose(void *handle)
{
	return 0;
}

char *
dlerror(void)
{
	char	   *m = failed ? (char *) "this server has plpgsql and dict_snowball linked in and loads no other library" : NULL;

	failed = false;
	return m;
}
