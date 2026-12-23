/* fix: 0064 | red: compile
 * System V shared memory: keys, children, the count of who is attached, and the end of a segment. */
#include <sys/ipc.h>
#include <sys/mman.h>
#include <sys/shm.h>
#include "t.h"
static long attached(int id) { struct shmid_ds d; return shmctl(id, IPC_STAT, &d) ? -1 : (long)d.shm_nattch; }
int main(void) {
  close(open("f", O_CREAT | O_RDWR, 0644)); key_t k = ftok("f", 'a'); T(k != -1); T(k == ftok("f", 'a')); T(k != ftok("f", 'b')); T(ftok("missing", 1) == -1 && errno == ENOENT);
  int id = shmget(k, 200000, IPC_CREAT | IPC_EXCL | 0600); T(id >= 0); T(shmget(k, 200000, IPC_CREAT | IPC_EXCL | 0600) == -1 && errno == EEXIST); T(shmget(k, 0, 0) == id); T(shmget(k, 1 << 20, 0) == -1 && errno == EINVAL);
  T(shmget(k + 1, 1, 0) == -1 && errno == ENOENT); T(shmget(k + 1, 0, IPC_CREAT) == -1 && errno == EINVAL);
  int *p = shmat(id, 0, 0); T(p != (void *)-1); T((size_t)p % SHMLBA == 0); T(p[0] == 0 && p[49999] == 0); R(attached(id));
  struct shmid_ds d; T(shmctl(id, IPC_STAT, &d) == 0 && d.shm_segsz == 200000 && d.shm_cpid == getpid() && d.shm_perm.__key == k); T((d.shm_perm.mode & 0777) == 0600);
  p[0] = 1; CHILD("child", R(attached(id)); T(p[0] == 1); p[1] = 2; int *q = shmat(shmget(k, 0, 0), 0, 0); T(q != p); R(attached(id)); T(q[1] == 2); q[2] = 3; R(shmdt(q)); R(attached(id))); T(p[1] == 2 && p[2] == 3); R(attached(id));
  R(shmdt(p)); R(shmdt(p)); R(attached(id)); p = shmat(id, 0, 0); T(p[1] == 2);
  R(shmctl(id, IPC_RMID, 0)); T(shmget(k, 0, 0) == -1 && errno == ENOENT); T(shmctl(id, IPC_STAT, &d) == 0 && (d.shm_perm.mode & SHM_DEST)); CHILD("child", p[3] = 4); T(p[3] == 4);
  T(shmget(k, 100, IPC_CREAT | 0600) != id); R(shmctl(shmget(k, 0, 0), IPC_RMID, 0)); R(shmdt(p)); T(shmctl(id, IPC_STAT, &d) == -1 && errno == EINVAL); T(shmat(id, 0, 0) == (void *)-1 && errno == EINVAL);
  id = shmget(IPC_PRIVATE, 4096, 0600); T(id != shmget(IPC_PRIVATE, 4096, 0600)); p = shmat(id, 0, 0); R(shmctl(id, IPC_RMID, 0)); pid_t c = fork(); if (!c) { p[0] = 6; for (;;) nap(1000); } nap(200); R(attached(id)); kill(c, SIGKILL); ended("killed", c); nap(100); R(attached(id)); T(p[0] == 6);
  return 0;
}
