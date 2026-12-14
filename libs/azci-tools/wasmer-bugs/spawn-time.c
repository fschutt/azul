// Spawns one executable many times and prints how long each posix_spawn took, in milliseconds.
//
//   wasixcc spawn-time.c -o spawn-time.wasm
//   wasmer run spawn-time.wasm --volume <dir>:/app -- <count> <path> [argument ...]
//
// The child's standard output goes to /dev/null. It is waited for before the next spawn.
// One line for each spawn: "spawn <number> <ms>". The exit status is 0 when every child ended with 0.
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: spawn-time <count> <path> [argument ...]\n");
        return 2;
    }
    int count = atoi(argv[1]);
    int bad = 0;
    int null_fd = open("/dev/null", O_WRONLY);
    if (null_fd < 0) {
        perror("/dev/null");
        return 2;
    }
    for (int i = 1; i <= count; i++) {
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, null_fd, 1);
        posix_spawn_file_actions_addclose(&actions, null_fd);
        pid_t pid;
        double t0 = now_ms();
        int err = posix_spawn(&pid, argv[2], &actions, NULL, argv + 2, environ);
        double ms = now_ms() - t0;
        posix_spawn_file_actions_destroy(&actions);
        if (err) {
            printf("posix_spawn %d: %s\n", i, strerror(err));
            bad = 1;
            continue;
        }
        int status = 0;
        waitpid(pid, &status, 0);
        if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
            printf("child %d ended with status %d\n", i, status);
            bad = 1;
        }
        printf("spawn %d %.2f\n", i, ms);
        fflush(stdout);
    }
    return bad;
}
