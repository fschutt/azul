/* fix: 0066 and 0068 | red: compile
 * A program asks how much of its call stack is left: less in a recursion, as much as before after it, and in a thread that of the thread. */
#include "t.h"
#include <pthread.h>
#ifdef __wasi__
#include <wasi/api_wasix.h>
static long long left(void) { return __wasi_thread_stack_left(); }
static long long size(void) { return __wasi_thread_stack_size(); }
#else
#include <sys/resource.h>
static __thread char *top;
static long long size(void) { return 8 << 20; }
static long long left(void) { char *here = __builtin_frame_address(0); if (!top) top = here + 4096; return size() - (top - here); }
#endif
static long long least;
static int __attribute__((noinline)) down(int n) { volatile char room[64]; room[n % 64] = 1; if (!n) { least = left(); return 0; } return down(n - 1) + room[n % 64]; }
static void look(void) {
  long long first = left();
  T(first > 0 && first <= size());
  T(down(1000) == 1000); T(least < first - 1000 * 16); T(least > 0);
  long long deep = least;
  T(down(10) == 10); T(least > deep); T(left() == first);
}
static void *thread(void *x) { look(); return x; }
int main(void) {
  look();
  pthread_t t; int made = pthread_create(&t, NULL, thread, NULL); T(pthread_join(t, NULL) == 0); T(made == 0);
  CHILD("a child", look());
  return 0;
}
