// lsdump <folder>: every entry of a folder as readdir gives it (name, d_type, d_ino) next to the st_ino of lstat; the last line counts the entries whose d_ino is the st_ino.
#include <dirent.h>
#include <stdio.h>
#include <sys/stat.h>

int main(int argc, char **argv) {
  const char *dir = argc > 1 ? argv[1] : ".";
  DIR *d = opendir(dir);
  if (!d) {
    perror("opendir");
    return 1;
  }
  struct dirent *e;
  struct stat st;
  char p[4096];
  long n = 0, same = 0;
  while ((e = readdir(d))) {
    snprintf(p, sizeof p, "%s/%s", dir, e->d_name);
    int ok = lstat(p, &st) == 0;
    printf("%s type %d ino %llu stat_ino %llu\n", e->d_name, e->d_type, (unsigned long long)e->d_ino, ok ? (unsigned long long)st.st_ino : 0ULL);
    n++;
    if (ok && (unsigned long long)st.st_ino == (unsigned long long)e->d_ino) same++;
  }
  closedir(d);
  printf("entries %ld, d_ino equal to st_ino %ld\n", n, same);
  return 0;
}
