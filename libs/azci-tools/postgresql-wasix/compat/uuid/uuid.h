/* The part of libuuid (e2fs) that contrib/uuid-ossp uses: modules.c */
#ifndef PG_WASIX_UUID_H
#define PG_WASIX_UUID_H
typedef unsigned char uuid_t[16];
void uuid_generate_time(uuid_t out);
void uuid_generate_random(uuid_t out);
int uuid_parse(const char *in, uuid_t out);
void uuid_unparse(const uuid_t in, char *out);
#endif
