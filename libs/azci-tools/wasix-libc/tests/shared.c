/* fix: 0062 | red: differs | in memory too
 * MAP_SHARED is shared: between a process and the children it forks (without a file, with a file, with a shm_open object), and between processes
 * that open the same object apart. Semaphores and mutexes in such memory work between processes; private memory stays private. */
#include <pthread.h>
#include <semaphore.h>
#include <stdatomic.h>
#include <sys/mman.h>
#include "t.h"
#define N 65536
#define RW (PROT_READ | PROT_WRITE)
struct room { sem_t there, back; pthread_mutex_t lock; pthread_cond_t cond; atomic_int sum; int plain, turn; char text[64]; };
static void *map(size_t n, int flags, int fd) { void *p = mmap(0, n, RW, flags, fd, 0); if (p == MAP_FAILED) { printf("mmap: %s\n", err(errno)); exit(0); } return p; }
static int down(sem_t *s) { struct timespec t; clock_gettime(CLOCK_REALTIME, &t); t.tv_sec += 10; int r; while ((r = sem_timedwait(s, &t)) && errno == EINTR); return r; }
static void furnish(struct room *r) {
  sem_init(&r->there, 1, 0); sem_init(&r->back, 1, 0);
  pthread_mutexattr_t m; pthread_mutexattr_init(&m); pthread_mutexattr_setpshared(&m, PTHREAD_PROCESS_SHARED); pthread_mutex_init(&r->lock, &m);
  pthread_condattr_t c; pthread_condattr_init(&c); pthread_condattr_setpshared(&c, PTHREAD_PROCESS_SHARED); pthread_cond_init(&r->cond, &c);
}
/* what a process and its child do in one room */
static void share(const char *what, struct room *r) {
  puts(what); furnish(r);
  CHILD("child writes", r->plain = 7; strcpy(r->text, "from the child")); T(r->plain == 7); T(!strcmp(r->text, "from the child"));
  pid_t p = fork(); /* a waiting child is woken and sees what was written after the fork */
  if (!p) { if (down(&r->there)) _exit(1); int seen = r->plain; r->plain = 9; sem_post(&r->back); _exit(seen == 8 ? 0 : 2); }
  nap(200); r->plain = 8; sem_post(&r->there); T(down(&r->back) == 0); T(r->plain == 9); ended("semaphore to and fro", p);
  pid_t many[8]; r->sum = 0; r->plain = 0; /* atomics and a mutex, eight processes */
  for (int i = 0; i < 8; i++) if (!(many[i] = fork())) { for (int k = 0; k < 20000; k++) atomic_fetch_add(&r->sum, 1); for (int k = 0; k < 2000; k++) { pthread_mutex_lock(&r->lock); r->plain++; pthread_mutex_unlock(&r->lock); } _exit(0); }
  for (int i = 0; i < 8; i++) waitpid(many[i], 0, 0);
  T(r->sum == 160000); T(r->plain == 16000);
  r->turn = 0; p = fork(); /* a condition variable */
  if (!p) { for (int i = 1; i < 200; i += 2) { pthread_mutex_lock(&r->lock); while (r->turn != i) pthread_cond_wait(&r->cond, &r->lock); r->turn++; pthread_cond_broadcast(&r->cond); pthread_mutex_unlock(&r->lock); } _exit(0); }
  for (int i = 0; i < 200; i += 2) { pthread_mutex_lock(&r->lock); while (r->turn != i) pthread_cond_wait(&r->cond, &r->lock); r->turn++; pthread_cond_broadcast(&r->cond); pthread_mutex_unlock(&r->lock); }
  ended("a hundred turns", p); T(r->turn == 200);
  p = fork(); if (!p) { r->plain = 5; sem_post(&r->back); for (;;) nap(1000); } /* a child that is killed takes nothing with it */
  down(&r->back); kill(p, SIGKILL); ended("killed", p); T(r->plain == 5);
  p = fork(); if (!p) { down(&r->there); _exit(0); } nap(100); kill(p, SIGKILL); ended("killed while it waits", p);
  p = fork(); if (!p) _exit(down(&r->there) ? 1 : 0); nap(100); sem_post(&r->there); ended("the next one is woken", p);
}
int main(int argc, char **argv) {
  if (argc > 1) { /* started by exec: finds the object by its name */
    int d = shm_open("/azci-room", O_RDWR, 0); T(d >= 0); struct room *r = map(sizeof *r, MAP_SHARED, d); T(!strcmp(r->text, "for the program"));
    strcpy(r->text, "from the program"); T(down(&r->there) == 0); sem_post(&r->back); return 0;
  }
  T(sizeof(struct room) < N);
  share("== no file", map(sizeof(struct room), MAP_SHARED | MAP_ANONYMOUS, -1));

  int f = open("f", O_CREAT | O_RDWR, 0644); T(ftruncate(f, N) == 0); struct room *r = map(N, MAP_SHARED, f);
  share("== a file", r);
  char b[64] = ""; strcpy(r->text, "through the mapping"); T(pread(f, b, sizeof b, offsetof(struct room, text)) == sizeof b && !strcmp(b, "through the mapping"));
  T(pwrite(f, "THROUGH", 7, offsetof(struct room, text)) == 7 && !strcmp(r->text, "THROUGH the mapping"));
  CHILD("another descriptor", int g = open("f", O_RDWR); struct room *o = map(N, MAP_SHARED, g); T(o != r); T(!strcmp(o->text, "THROUGH the mapping")); strcpy(o->text, "from another"));
  T(!strcmp(r->text, "from another")); R(msync(r, N, MS_SYNC)); R(munmap(r, N));
  T(pread(f, b, sizeof b, offsetof(struct room, text)) == sizeof b && !strcmp(b, "from another"));
  int ro = open("f", O_RDONLY); T(mmap(0, N, RW, MAP_SHARED, ro, 0) == MAP_FAILED && errno == EACCES);
  char *p = map(N, MAP_PRIVATE, f); p[offsetof(struct room, text)] = 'F';
  CHILD("private", T(!strcmp(p + offsetof(struct room, text), "From another")); p[offsetof(struct room, text)] = 'X'); T(!strcmp(p + offsetof(struct room, text), "From another"));
  T(pread(f, b, sizeof b, offsetof(struct room, text)) == sizeof b && !strcmp(b, "from another")); R(munmap(p, N));

  shm_unlink("/azci-room"); T(shm_open("/azci-room", O_RDWR, 0) == -1 && errno == ENOENT);
  int d = shm_open("/azci-room", O_CREAT | O_EXCL | O_RDWR, 0600); T(d >= 0); T(ftruncate(d, N) == 0); struct stat st; T(fstat(d, &st) == 0 && st.st_size == N);
  T(shm_open("/azci-room", O_CREAT | O_EXCL | O_RDWR, 0600) == -1 && errno == EEXIST);
  r = map(N, MAP_SHARED, d); T(r->plain == 0 && r->text[0] == 0); share("== shm_open", r);
  strcpy(r->text, "for the program"); while (!sem_trywait(&r->there)); while (!sem_trywait(&r->back)); fflush(stdout); /* a program that shares nothing but the name */
  pid_t c = fork(); if (!c) { execl("./prog", "prog", "named", (char *)0); _exit(127); }
  nap(300); sem_post(&r->there); T(down(&r->back) == 0); ended("a program", c); T(!strcmp(r->text, "from the program"));
  R(shm_unlink("/azci-room")); T(shm_open("/azci-room", O_RDWR, 0) == -1 && errno == ENOENT); CHILD("without its name", strcpy(r->text, "still here")); T(!strcmp(r->text, "still here"));

  puts("== memory of its own"); /* private, new and zero, also after shared memory was there; growing the heap moves nothing */
  char *own = map(N, MAP_PRIVATE | MAP_ANONYMOUS, -1); own[0] = 1; CHILD("child", T(own[0] == 1); own[0] = 2); T(own[0] == 1);
  char *big = malloc(48 << 20); memset(big, 1, 48 << 20); T(!strcmp(r->text, "still here")); CHILD("after growth", strcpy(r->text, "grown")); T(!strcmp(r->text, "grown"));
  R(munmap(r, N)); int clean = 1; for (int i = 0; i < 8; i++) { char *z = map(N, i & 1 ? MAP_SHARED | MAP_ANONYMOUS : MAP_PRIVATE | MAP_ANONYMOUS, -1); for (int k = 0; k < N; k++) clean &= !z[k]; memset(z, 'x', N); if (i & 2) munmap(z, N); } T(clean);
  sem_unlink("/azci-sem"); sem_t *s = sem_open("/azci-sem", O_CREAT | O_EXCL, 0600, 0); T(s != SEM_FAILED);
  if (s != SEM_FAILED) { c = fork(); if (!c) { sem_t *o = sem_open("/azci-sem", 0); _exit(o == SEM_FAILED ? 3 : down(o) ? 1 : 0); } nap(200); sem_post(s); ended("sem_open", c); R(sem_unlink("/azci-sem")); }
  return 0;
}
