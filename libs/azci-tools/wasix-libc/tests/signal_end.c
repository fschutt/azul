/* fix: 0037 | red: differs
 * A process that a signal ends is told to its parent as WIFSIGNALED with that signal: kill, raise, abort, the default after a handler, a blocked signal. */
#include "t.h"
static void on(int s) { (void)s; write(1, "handler\n", 8); }
int main(void) {
  int sigs[] = {SIGTERM, SIGKILL, SIGHUP, SIGINT, SIGUSR1, SIGPIPE, SIGALRM}; char n[32];
  for (int i = 0; i < 7; i++) { sprintf(n, "kill self %d", sigs[i]); CHILD(n, kill(getpid(), sigs[i]); nap(200); _exit(9)); sprintf(n, "raise %d", sigs[i]); CHILD(n, raise(sigs[i]); _exit(9)); }
  CHILD("abort", abort()); CHILD("abort with a handler", signal(SIGABRT, on); abort()); CHILD("abort, ignored", signal(SIGABRT, SIG_IGN); abort());
  CHILD("abort, blocked", sigset_t b; sigemptyset(&b); sigaddset(&b, SIGABRT); sigprocmask(SIG_BLOCK, &b, 0); abort());
  CHILD("handler, then default", signal(SIGTERM, on); raise(SIGTERM); signal(SIGTERM, SIG_DFL); raise(SIGTERM); _exit(9));
  CHILD("SA_RESETHAND", struct sigaction a = {.sa_handler = on, .sa_flags = SA_RESETHAND}; sigaction(SIGTERM, &a, 0); raise(SIGTERM); raise(SIGTERM); _exit(9));
  CHILD("ignored", signal(SIGTERM, SIG_IGN); raise(SIGTERM); _exit(7)); CHILD("SIGCHLD default", raise(SIGCHLD); _exit(7)); CHILD("SIGCONT default", raise(SIGCONT); _exit(7));
  CHILD("blocked, then unblocked", sigset_t b; sigemptyset(&b); sigaddset(&b, SIGTERM); sigprocmask(SIG_BLOCK, &b, 0); raise(SIGTERM); write(1, "still here\n", 11); sigprocmask(SIG_UNBLOCK, &b, 0); _exit(9));
  for (int i = 0; i < 2; i++) { fflush(stdout); pid_t p = fork(); if (!p) { for (;;) nap(1000); } nap(200); kill(p, i ? SIGKILL : SIGTERM); ended(i ? "SIGKILL from the parent" : "SIGTERM from the parent", p); }
  int codes[] = {0, 1, 78, 79, 80, 126, 127, 128, 143, 255}; for (int i = 0; i < 10; i++) { sprintf(n, "_exit %d", codes[i]); CHILD(n, _exit(codes[i])); }
  CHILD("_exit 256", _exit(256)); CHILD("exit -1", exit(-1));
  return 0;
}
