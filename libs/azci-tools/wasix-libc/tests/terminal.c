/* fix: 0054 | red: differs
 * A file and a pipe are no terminal for any of the calls that ask one. */
#include <sys/ioctl.h>
#include <termios.h>
#include "t.h"
static void ask(const char *w, int d) { struct termios t; struct winsize z = {0}; memset(&t, 0, sizeof t); puts(w); R(isatty(d)); R(tcgetattr(d, &t)); R(tcsetattr(d, TCSANOW, &t)); R(ioctl(d, TIOCGWINSZ, &z)); R(ioctl(d, TIOCSWINSZ, &z)); R(tcgetpgrp(d)); R(tcsetpgrp(d, getpgrp())); }
int main(void) { int p[2]; pipe(p); ask("pipe", p[0]); ask("file", open("f", O_CREAT | O_RDWR, 0644)); ask("not open", 987); ask("stdin, a file", 0); ask("stdout, a pipe", 1); return 0; }
