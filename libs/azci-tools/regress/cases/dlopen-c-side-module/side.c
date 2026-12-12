#include <stdio.h>
int side_value = 41;
int side_add(int a, int b) { return a + b + side_value - 41; }
const char *side_name(void) { return "side module"; }
void side_hello(void) { puts("hello from the side module, through the libc of the main module"); }
