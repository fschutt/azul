#include <stdio.h>
#include <unistd.h>
int main(void) { pid_t p = fork(); if (p == 0) _exit(0); puts("forked"); return 0; }
