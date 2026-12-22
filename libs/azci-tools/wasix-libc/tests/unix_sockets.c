/* fix: 0040 | red: differs | in memory too
 * AF_UNIX stream sockets on a path and on an abstract name, between two processes. */
#include <stddef.h>
#include <sys/socket.h>
#include <sys/un.h>
#include "t.h"
static socklen_t name(struct sockaddr_un *a, const char *n) { memset(a, 0, sizeof *a); a->sun_family = AF_UNIX; size_t l = strlen(n); memcpy(a->sun_path, n, l); if (n[0] != '@') return offsetof(struct sockaddr_un, sun_path) + l + 1; a->sun_path[0] = 0; return offsetof(struct sockaddr_un, sun_path) + l; }
static void talk(const char *n) {
  struct sockaddr_un a, b; socklen_t l = name(&a, n), k = sizeof b; printf("name %s\n", n); int s = socket(AF_UNIX, SOCK_STREAM, 0); T(s >= 0); R(bind(s, (void *)&a, l)); R(listen(s, 4));
  T(getsockname(s, (void *)&b, &k) == 0 && b.sun_family == AF_UNIX && k == l && !memcmp(a.sun_path, b.sun_path, l - offsetof(struct sockaddr_un, sun_path)));
  int t = socket(AF_UNIX, SOCK_STREAM, 0); R(bind(t, (void *)&a, l)); close(t); fflush(stdout);
  pid_t p = fork(); if (!p) { close(s); int c = socket(AF_UNIX, SOCK_STREAM, 0); if (connect(c, (void *)&a, l)) _exit(10); k = sizeof b; if (getpeername(c, (void *)&b, &k) || k != l) _exit(11); if (write(c, "hello", 5) != 5) _exit(12); char r[8]; if (read(c, r, 8) != 3) _exit(13); _exit(read(c, r, 8) == 0 ? 0 : 14); }
  k = sizeof b; int c = accept(s, (void *)&b, &k); T(c >= 0); char r[8]; R(read(c, r, 8)); R(write(c, "bye", 3)); close(c); ended("client", p); close(s);
}
int main(void) {
  talk("sock"); struct stat st; T(lstat("sock", &st) == 0); struct sockaddr_un a; socklen_t l = name(&a, "sock"); int c = socket(AF_UNIX, SOCK_STREAM, 0); R(connect(c, (void *)&a, l)); R(unlink("sock")); R(connect(c, (void *)&a, l));
  mkdir("dir", 0755); talk("dir/sock"); talk("@azlin-libc-test"); l = name(&a, "missing/sock"); R(bind(c, (void *)&a, l)); R(bind(c, (void *)&a, 1)); close(c);
  return 0;
}
