/* hello.c: the smallest program, for the cost of a start. child mode: no output, exit 0. */
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
  if (argc > 1 && !strcmp(argv[1], "quiet")) return 0;
  puts("hello");
  return 0;
}
