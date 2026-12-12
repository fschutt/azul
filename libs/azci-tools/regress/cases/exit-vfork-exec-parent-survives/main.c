#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static int wait_word = 0;

static int wait_for_child(pid_t child) {
  int status;
  pid_t pid;

  do {
    pid = waitpid(child, &status, 0);
  } while (pid < 0 && errno == EINTR);

  if (pid < 0) {
    perror("waitpid");
    return EXIT_FAILURE;
  }
  if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
    printf("child ended with status %d\n", status);
    return EXIT_FAILURE;
  }
  return EXIT_SUCCESS;
}

static int expect_atomic_wait_timeout(void) {
  int result = __builtin_wasm_memory_atomic_wait32(&wait_word, 0, 1000000LL);
  if (result != 2) {
    printf("expected atomic wait timeout, got %d\n", result);
    return EXIT_FAILURE;
  }
  return EXIT_SUCCESS;
}

int main(int argc, char** argv) {
  if (argc != 2) {
    return EXIT_FAILURE;
  }

  pid_t child;
  if (strcmp(argv[1], "vfork_exec") == 0) {
    child = vfork();
    if (child == 0) {
      execl("./child.wasm", "child.wasm", NULL);
      perror("execl");
      _Exit(EXIT_FAILURE);
    }
  } else if (strcmp(argv[1], "fork") == 0) {
    child = fork();
    if (child == 0) {
      _Exit(EXIT_SUCCESS);
    }
  } else {
    return EXIT_FAILURE;
  }

  if (child < 0) {
    perror("fork");
    return EXIT_FAILURE;
  }
  if (wait_for_child(child) != EXIT_SUCCESS) {
    return EXIT_FAILURE;
  }
  if (expect_atomic_wait_timeout() != EXIT_SUCCESS) {
    return EXIT_FAILURE;
  }

  puts("parent survived");
  return EXIT_SUCCESS;
}
