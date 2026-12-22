/* Two runs of the engine at one moment (apart.sh): "keep" makes shared memory under every kind of name and holds it until the file "stop" is there,
 * "look" must find none of it. */
#include <sys/ipc.h>
#include <sys/mman.h>
#include <sys/shm.h>
#include "t.h"
#define N 65536
int main(int argc, char **argv) {
  int keep = argc > 1 && !strcmp(argv[1], "keep");
  if (keep) {
    int d = shm_open("/apart", O_CREAT | O_EXCL | O_RDWR, 0666); ftruncate(d, N); char *p = mmap(0, N, PROT_READ | PROT_WRITE, MAP_SHARED, d, 0); strcpy(p, "SECRET-OF-ONE-RUN");
    int id = shmget(4711, N, IPC_CREAT | IPC_EXCL | 0666); char *q = shmat(id, 0, 0); strcpy(q, "SECRET-OF-ONE-RUN");
    int t = open("/tmp/apart", O_CREAT | O_RDWR, 0666); ftruncate(t, N); char *r = mmap(0, N, PROT_READ | PROT_WRITE, MAP_SHARED, t, 0); strcpy(r, "SECRET-OF-ONE-RUN");
    char *s = mmap(0, N, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0); strcpy(s, "SECRET-OF-ONE-RUN");
    T(d >= 0 && id >= 0 && t >= 0 && s != MAP_FAILED); close(open("ready", O_CREAT | O_WRONLY, 0644));
    for (int i = 0; i < 600 && access("stop", F_OK); i++) nap(100);
    T(!strcmp(p, "SECRET-OF-ONE-RUN") && !strcmp(q, "SECRET-OF-ONE-RUN") && !strcmp(r, "SECRET-OF-ONE-RUN") && !strcmp(s, "SECRET-OF-ONE-RUN")); return 0;
  }
  T(shm_open("/apart", O_RDWR, 0) == -1 && errno == ENOENT); T(shmget(4711, 0, 0) == -1 && errno == ENOENT); T(open("/tmp/apart", O_RDWR) == -1 && errno == ENOENT);
  int found = 0; for (int id = 0; id < 1 << 16; id++) { char *p = shmat(id, 0, SHM_RDONLY); if (p != (void *)-1) { found++; shmdt(p); } } T(found == 0);
  int d = shm_open("/apart", O_CREAT | O_EXCL | O_RDWR, 0666); T(d >= 0); ftruncate(d, N); char *p = mmap(0, N, PROT_READ | PROT_WRITE, MAP_SHARED, d, 0); T(p[0] == 0); strcpy(p, "MINE");
  int id = shmget(4711, N, IPC_CREAT | IPC_EXCL | 0666); char *q = shmat(id, 0, 0); T(q[0] == 0); strcpy(q, "MINE");
  for (int i = 0, clean = 1; i < 64; i++) { char *z = mmap(0, 16 * N, PROT_READ | PROT_WRITE, (i & 1 ? MAP_SHARED : MAP_PRIVATE) | MAP_ANONYMOUS, -1, 0); for (int k = 0; k < 16 * N; k += 64) clean &= !z[k]; if (i == 63) T(clean); }
  return 0;
}
