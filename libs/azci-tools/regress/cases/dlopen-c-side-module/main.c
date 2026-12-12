#include <dlfcn.h>
#include <stdio.h>
int main(int argc, char **argv) {
  const char *p = argc > 1 ? argv[1] : "/app/libside.so";
  void *h = dlopen(p, RTLD_NOW | RTLD_GLOBAL);
  if (!h) { printf("dlopen failed: %s\n", dlerror()); return 2; }
  int (*add)(int, int) = (int (*)(int, int))dlsym(h, "side_add");
  if (!add) { printf("dlsym failed: %s\n", dlerror()); return 3; }
  const char *(*name)(void) = (const char *(*)(void))dlsym(h, "side_name");
  void (*hello)(void) = (void (*)(void))dlsym(h, "side_hello");
  printf("dlopen ok: side_add(40,2)=%d name=%s\n", add(40, 2), name ? name() : "(none)");
  if (hello) hello();
  return dlclose(h) == 0 ? 0 : 4;
}
