// Wasmer 7.6.0: every fd_readdir call lists the whole directory again, with a stat for each
// entry, and then skips to the cookie. Reading a directory of n entries takes n * n / k work
// for a buffer of k entries. A folder of a few thousand files makes a program like grit's
// status run for minutes.
//
//   wasixcc readdir-big.c -o readdir-big.wasm
//   wasmer run readdir-big.wasm --volume .:/app
//
// It makes 20000 files, lists them and counts each name. Expected: "listed 20000 files, each
// once" within a few seconds. Seen on stock Wasmer: the same text after minutes.
#include <dirent.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define FILES 20000

int main(void) {
    mkdir("/app/readdir-big", 0755);
    char name[64];
    for (int i = 0; i < FILES; i++) {
        snprintf(name, sizeof name, "/app/readdir-big/file-%05d.txt", i);
        int fd = open(name, O_CREAT | O_WRONLY, 0644);
        if (fd < 0) {
            perror(name);
            return 1;
        }
        close(fd);
    }
    unsigned char *seen = calloc(FILES, 1);
    struct timespec start, end;
    clock_gettime(CLOCK_MONOTONIC, &start);
    DIR *dir = opendir("/app/readdir-big");
    if (!dir) {
        perror("opendir");
        return 1;
    }
    int files = 0, wrong = 0;
    struct dirent *entry;
    while ((entry = readdir(dir)) != NULL) {
        int number;
        if (sscanf(entry->d_name, "file-%d.txt", &number) != 1) {
            continue;
        }
        if (number < 0 || number >= FILES || seen[number]++) {
            wrong++;
        }
        files++;
    }
    closedir(dir);
    clock_gettime(CLOCK_MONOTONIC, &end);
    double seconds = (end.tv_sec - start.tv_sec) + (end.tv_nsec - start.tv_nsec) / 1e9;
    printf("listed %d files, %s (%.1f s)\n", files, wrong ? "some twice or unknown" : "each once", seconds);
    for (int i = 0; i < FILES; i++) {
        snprintf(name, sizeof name, "/app/readdir-big/file-%05d.txt", i);
        unlink(name);
    }
    rmdir("/app/readdir-big");
    // the exit code carries the speed: stock Wasmer needs minutes
    return (files == FILES && !wrong && seconds < 30.0) ? 0 : 1;
}
