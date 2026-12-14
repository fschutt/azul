// rd <folder> <passes> [s]: reads a folder to its end <passes> times; with "s" it also stats every entry. Prints how many entries it saw.
#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>

int main(int argc, char **argv) {
  const char *dir = argc > 1 ? argv[1] : "/a/d10k";
  int passes = argc > 2 ? atoi(argv[2]) : 20;
  int dostat = argc > 3 && argv[3][0] == 's';
  long cnt = 0, stats = 0;
  char p[4096];
  struct stat st;
  for (int i = 0; i < passes; i++) {
    DIR *d = opendir(dir);
    if (!d) {
      perror("opendir");
      return 1;
    }
    struct dirent *e;
    while ((e = readdir(d))) {
      cnt++;
      if (dostat) {
        snprintf(p, sizeof p, "%s/%s", dir, e->d_name);
        if (stat(p, &st) == 0) stats++;
      }
    }
    closedir(d);
  }
  printf("%ld %ld\n", cnt, stats);
  return 0;
}
