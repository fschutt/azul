/* What run_program_bed.py lets one machine run on the other: each word is one thing that a program may do or must not be able to do.
 * It prints "yes" when it could and "no: why" when it could not. */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static int said(int ok) {
    if (ok) puts("yes"); else printf("no: %s\n", strerror(errno));
    fflush(stdout);
    return 0;
}

int main(int argc, char **argv) {
    const char *what = argc > 1 ? argv[1] : "";
    const char *arg = argc > 2 ? argv[2] : "";
    if (!strcmp(what, "words")) { for (int i = 2; i < argc; i++) printf("[%s]\n", argv[i]); return 0; }
    if (!strcmp(what, "exit")) { fprintf(stderr, "to the error output\n"); return atoi(arg); }
    if (!strcmp(what, "abort")) abort();
    if (!strcmp(what, "env")) { for (char **e = environ; *e; e++) puts(*e); return 0; }
    if (!strcmp(what, "read")) { char b[200] = {0}; int f = open(arg, O_RDONLY); if (f >= 0 && read(f, b, 199) >= 0) { printf("yes: %s\n", b); return 0; } return said(0); }
    if (!strcmp(what, "list")) { return said(open(arg, O_RDONLY | O_DIRECTORY) >= 0); }
    if (!strcmp(what, "write")) { int f = open(arg, O_WRONLY | O_CREAT, 0600); return said(f >= 0 && write(f, "x\n", 2) == 2); }
    if (!strcmp(what, "cut")) { return said(truncate(arg, 0) == 0); }
    if (!strcmp(what, "mode")) { return said(chmod(arg, 0777) == 0); }
    if (!strcmp(what, "link")) { return said(link(arg, "taken") == 0); }
    if (!strcmp(what, "kill")) { return said(kill(atoi(arg), SIGTERM) == 0); }
    if (!strcmp(what, "tgkill")) { return said(syscall(SYS_tgkill, atoi(arg), atoi(arg), SIGTERM) == 0); }
    if (!strcmp(what, "limit")) { struct rlimit l = {64, 64}; return said(prlimit(atoi(arg), RLIMIT_NOFILE, &l, 0) == 0); }
    if (!strcmp(what, "memory")) { char b[8]; struct iovec i = {b, 8}, o = {main, 8}; return said(process_vm_readv(atoi(arg), &i, 1, &o, 1, 0) == 8); }
    if (!strcmp(what, "owner")) { int p[2]; return said(pipe(p) == 0 && fcntl(p[0], F_SETOWN, atoi(arg)) == 0); }
    if (!strcmp(what, "inet")) { return said(socket(AF_INET, SOCK_STREAM, 0) >= 0); }
    if (!strcmp(what, "unix")) { return said(socket(AF_UNIX, SOCK_STREAM, 0) >= 0); }
    if (!strcmp(what, "datagram")) { int p[2]; return said(socketpair(AF_UNIX, SOCK_DGRAM, 0, p) == 0); }
    if (!strcmp(what, "pair")) { int p[2]; return said(socketpair(AF_UNIX, SOCK_STREAM, 0, p) == 0); }
    if (!strcmp(what, "hang")) { puts("hanging"); fflush(stdout); for (;;) pause(); }
    if (!strcmp(what, "eat")) { for (;;) { char *m = malloc(64 << 20); if (!m) return 9; memset(m, 1, 64 << 20); } }
    if (!strcmp(what, "talk")) { char b[1024]; memset(b, 'a', 1023); b[1023] = '\n'; for (;;) if (write(1, b, 1024) < 0) return 9; }
    if (!strcmp(what, "leave")) {
        /* a grandchild in a session of its own, which the program does not wait for */
        if (fork() == 0) {
            setsid();
            if (fork() == 0) { signal(SIGHUP, SIG_IGN); signal(SIGTERM, SIG_IGN); execl("/usr/bin/sleep", "sleep", arg, (char *)0); _exit(1); }
            _exit(0);
        }
        wait(0);
        printf("left one\n");
        return 0;
    }
    fprintf(stderr, "what?\n");
    return 64;
}
