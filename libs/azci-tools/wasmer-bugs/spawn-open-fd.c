// Wasmer 7.6.0: posix_spawn with an "open" file action on a descriptor that is already open
// fails with EEXIST. POSIX closes the descriptor first. (std::process::Command with stdin
// set to null does exactly this, so a cargo under WASIX cannot start rustc.)
//
//   wasixcc spawn-open-fd.c -o spawn-open-fd.wasm
//   wasmer run spawn-open-fd.wasm --volume .:/app
//
// Expected: "posix_spawn: 0", "child ran". Seen: "posix_spawn: 20 (File exists)".
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>

extern char **environ;

int main(int argc, char **argv) {
    if (argc > 1) {
        puts("child ran");
        return 0;
    }
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDONLY, 0);
    char *args[] = {"/app/spawn-open-fd.wasm", "child", NULL};
    pid_t pid;
    int err = posix_spawn(&pid, args[0], &actions, NULL, args, environ);
    printf("posix_spawn: %d (%s)\n", err, strerror(err));
    if (err) {
        return 1;
    }
    int status = 0;
    waitpid(pid, &status, 0);
    return WEXITSTATUS(status);
}
