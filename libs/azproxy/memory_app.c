/* An app that shares memory with its child processes, for the trial of azrun on a server (azproxy-on-host.sh, MEMORY_WASM). It shows that the engine
 * gets every system call that such an app needs: the list of calls of an app ends the trial red when it refuses one.
 *
 * memory_app.wasm PORT listens on 127.0.0.1:PORT. For each request it maps memory in three ways, and each time a child process waits for a semaphore in
 * it and writes a number there. The answer is one line:
 *   memory: without a name 11, by name 22, a file 33
 * A part that went wrong stands there with its reason, for example "by name: shm_open failed, errno 52".
 *
 * Built with the libc azlin10 of the tools list, the first one whose shared memory reaches a child:
 *   WASIXCC_SYSROOT_PREFIX=SYSROOTS WASIXCC_WASM_EXCEPTIONS=no wasixcc -O1 -D_GNU_SOURCE -o memory_app.wasm memory_app.c */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <semaphore.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define SIZE (1 << 20)
#define NAME "/azrun-trial"
#define FILE_NAME "/tmp/azrun-trial"

struct room {
  sem_t go;
  int number;
  char rest[SIZE - sizeof(sem_t) - sizeof(int)];
};

/* A child waits for its turn and writes `number` into the memory of `fd` (-1: memory without a name). What happened goes to `said`. */
static void child_writes(int fd, int number, char *said, size_t most) {
  struct room *room = mmap(NULL, SIZE, PROT_READ | PROT_WRITE, fd < 0 ? MAP_SHARED | MAP_ANONYMOUS : MAP_SHARED, fd, 0);
  if (room == MAP_FAILED) {
    snprintf(said, most, "mmap failed, errno %d", errno);
    return;
  }
  memset(room, 0, SIZE);
  if (sem_init(&room->go, 1, 0) != 0) {
    snprintf(said, most, "sem_init failed, errno %d", errno);
    munmap(room, SIZE);
    return;
  }
  pid_t child = fork();
  if (child == 0) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += 10;
    int waited;
    do waited = sem_timedwait(&room->go, &until);
    while (waited != 0 && errno == EINTR);
    if (waited != 0) _exit(1);
    room->number = number;
    _exit(0);
  }
  if (child < 0) {
    snprintf(said, most, "fork failed, errno %d", errno);
  } else {
    int status = 0;
    pid_t ended;
    sem_post(&room->go);
    do ended = waitpid(child, &status, 0);
    while (ended < 0 && errno == EINTR);
    if (ended != child) snprintf(said, most, "waitpid failed, errno %d", errno);
    else if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) snprintf(said, most, "the child ended with status %d", status);
    else snprintf(said, most, "%d", room->number);
  }
  munmap(room, SIZE);
}

static void by_name(char *said, size_t most) {
  shm_unlink(NAME); /* one that an ended process left */
  int fd = shm_open(NAME, O_CREAT | O_EXCL | O_RDWR, 0600);
  if (fd < 0) {
    snprintf(said, most, "shm_open failed, errno %d", errno);
    return;
  }
  if (ftruncate(fd, SIZE) != 0) snprintf(said, most, "ftruncate failed, errno %d", errno);
  else child_writes(fd, 22, said, most);
  close(fd);
  shm_unlink(NAME);
}

static void in_a_file(char *said, size_t most) {
  int fd = open(FILE_NAME, O_CREAT | O_TRUNC | O_RDWR, 0600);
  if (fd < 0) {
    snprintf(said, most, "open failed, errno %d", errno);
    return;
  }
  if (ftruncate(fd, SIZE) != 0) snprintf(said, most, "ftruncate failed, errno %d", errno);
  else child_writes(fd, 33, said, most);
  close(fd);
  unlink(FILE_NAME);
}

/* Reads a request up to its empty line. 0: the other side closed, sent too much or was silent for five seconds. */
static int asked(int line) {
  char text[8192];
  size_t have = 0;
  struct timeval most = {5, 0};
  setsockopt(line, SOL_SOCKET, SO_RCVTIMEO, &most, sizeof most);
  while (have < sizeof text - 1) {
    ssize_t got = recv(line, text + have, sizeof text - 1 - have, 0);
    if (got < 0 && errno == EINTR) continue;
    if (got <= 0) return 0;
    have += (size_t)got;
    text[have] = 0;
    if (strstr(text, "\r\n\r\n")) return 1;
  }
  return 0;
}

static void answer(int line) {
  char none[80], named[80], file[80], body[320], all[512];
  child_writes(-1, 11, none, sizeof none);
  by_name(named, sizeof named);
  in_a_file(file, sizeof file);
  int length = snprintf(body, sizeof body, "memory: without a name %s, by name %s, a file %s\n", none, named, file);
  int size = snprintf(all, sizeof all, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s", length, body);
  for (int sent = 0; sent < size;) {
    ssize_t more = send(line, all + sent, (size_t)(size - sent), 0);
    if (more < 0 && errno == EINTR) continue;
    if (more <= 0) return;
    sent += (int)more;
  }
}

int main(int argc, char **argv) {
  int port = argc == 2 ? atoi(argv[1]) : 0;
  if (port < 1 || port > 65535) {
    fputs("memory_app PORT\n", stderr);
    return 2;
  }
  signal(SIGPIPE, SIG_IGN);
  int door = socket(AF_INET, SOCK_STREAM, 0), yes = 1;
  struct sockaddr_in here = {.sin_family = AF_INET, .sin_port = htons((unsigned short)port)};
  here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  if (door < 0 || setsockopt(door, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof yes) != 0 || bind(door, (struct sockaddr *)&here, sizeof here) != 0 || listen(door, 16) != 0) {
    perror("memory_app");
    return 1;
  }
  for (;;) {
    int line = accept(door, NULL, NULL);
    if (line < 0) {
      if (errno == EINTR || errno == ECONNABORTED) continue;
      perror("accept");
      return 1;
    }
    if (asked(line)) answer(line);
    close(line);
  }
}
