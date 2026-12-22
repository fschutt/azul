/* Linked into the PostgreSQL server for WASIX (build.sh).
 * 1. The server loads its modules (plpgsql, the encodings, contrib) with dlopen. Here they are linked in, and dlopen finds them by their file name in
 *    the table that build.sh writes (modules.inc). lib/ holds a small file for each, because the server looks for the file first.
 * 2. The functions of libuuid that contrib/uuid-ossp calls.
 * 3. The names under which libpq knows two functions of the server (subscriptions, dblink and postgres_fdw talk to other servers with it). */
#include "postgres.h"
#include "fmgr.h"
#include "mb/pg_wchar.h"
#include "replication/output_plugin.h"
#include "archive/archive_module.h"

#include <dlfcn.h>
#include <sys/time.h>
#include <unistd.h>
#include <uuid/uuid.h>

struct sym { const char *name; void *addr; };
struct lib { const char *file; const struct sym *syms; };
#define FN(name) extern Datum name(PG_FUNCTION_ARGS); extern const Pg_finfo_record *CppConcat(pg_finfo_, name) (void)
#define ROW(name) {#name, (void *) name}, {"pg_finfo_" #name, (void *) CppConcat(pg_finfo_, name)}
#include "modules.inc"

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
	char	   *m = failed ? (char *) "this server has its modules linked in and loads no other library" : NULL;

	failed = false;
	return m;
}

/* RFC 9562: version 4, and version 1 with a random node, as the machine has no address to give away */
static void
mark(uuid_t u, int version)
{
	u[6] = (u[6] & 0x0f) | (version << 4);
	u[8] = (u[8] & 0x3f) | 0x80;
}

void
uuid_generate_random(uuid_t out)
{
	if (!pg_strong_random(out, sizeof(uuid_t)))
		ereport(ERROR, (errcode(ERRCODE_INTERNAL_ERROR), errmsg("could not generate random values")));
	mark(out, 4);
}

void
uuid_generate_time(uuid_t out)
{
	static unsigned char node[8];	/* the clock sequence and the node of this process */
	static uint64 last = 0;
	static pid_t owner = 0;
	struct timeval tv;
	uint64		t;

	if (owner != getpid())
	{
		if (!pg_strong_random(node, sizeof node))
			ereport(ERROR, (errcode(ERRCODE_INTERNAL_ERROR), errmsg("could not generate random values")));
		node[2] |= 1;			/* multicast: no address of a real card */
		owner = getpid();
	}
	gettimeofday(&tv, NULL);
	t = (uint64) tv.tv_sec * 10000000 + (uint64) tv.tv_usec * 10 + UINT64CONST(0x01B21DD213814000);
	if (t <= last)
		t = last + 1;
	last = t;
	for (int i = 0; i < 4; i++)
		out[i] = t >> (24 - 8 * i);
	out[4] = t >> 40;
	out[5] = t >> 32;
	out[6] = t >> 56;
	out[7] = t >> 48;
	memcpy(out + 8, node, 8);
	mark(out, 1);
}

int
uuid_parse(const char *in, uuid_t out)
{
	int			n = 0;

	for (int i = 0; i < 36; i++)
	{
		if (i == 8 || i == 13 || i == 18 || i == 23)
		{
			if (in[i] != '-')
				return -1;
			continue;
		}
		if (!isxdigit((unsigned char) in[i]))
			return -1;
		int			d = in[i] <= '9' ? in[i] - '0' : (in[i] | 32) - 'a' + 10;

		out[n / 2] = n % 2 ? out[n / 2] | d : d << 4;
		n++;
	}
	return in[36] ? -1 : 0;
}

void
uuid_unparse(const uuid_t in, char *out)
{
	for (int i = 0; i < 16; i++)
		out += sprintf(out, i == 4 || i == 6 || i == 8 || i == 10 ? "-%02x" : "%02x", in[i]);
}

#undef pg_char_to_encoding
#undef pg_encoding_to_char
extern int	pg_char_to_encoding(const char *name);
extern const char *pg_encoding_to_char(int encoding);

int
pg_char_to_encoding(const char *name)
{
	return pg_char_to_encoding_private(name);
}

const char *
pg_encoding_to_char(int encoding)
{
	return pg_encoding_to_char_private(encoding);
}
