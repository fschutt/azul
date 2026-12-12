// Wasmer 7.6.0: a thread that still waits on an atomic when the main thread of its process
// returns is not stopped. It keeps its stack and the linear memory of the process alive for as
// long as the parent lives. The parent starts COUNT children (default 24); each child fills
// 64 MB, starts a thread that waits on an atomic (memory.atomic.wait32, as the futex of the Rust
// standard library does) and returns.
//
//   wasixcc -pthread exit-with-waiting-thread.c -o exit-with-waiting-thread.wasm
//   wasmer run exit-with-waiting-thread.wasm --volume .:/app
//
// Expected: the memory of the wasmer process stays near the size of one child, and its thread
// count stays low. Seen: about 64 MB and one thread more per child. The parent prints
// "children done" and then sleeps for 3 seconds so that the process can be measured.
#include <pthread.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static int flag = 0;

static void *waiter(void *arg) {
    for (;;) {
        __builtin_wasm_memory_atomic_wait32(&flag, 0, -1);
    }
    return arg;
}

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "child") == 0) {
        size_t size = 64u << 20;
        char *block = malloc(size);
        memset(block, 1, size);
        pthread_t t;
        pthread_create(&t, NULL, waiter, block);
        usleep(100000);
        return block[size / 2] == 1 ? 0 : 1;
    }
    int count = argc > 1 ? atoi(argv[1]) : 24;
    for (int i = 0; i < count; i++) {
        char *args[] = {"/app/exit-with-waiting-thread.wasm", "child", NULL};
        pid_t pid;
        int err = posix_spawn(&pid, args[0], NULL, NULL, args, environ);
        if (err) {
            printf("posix_spawn: %d (%s)\n", err, strerror(err));
            return 1;
        }
        int status = 0;
        waitpid(pid, &status, 0);
    }
    printf("children done\n");
    fflush(stdout);
    sleep(3);
    return 0;
}
