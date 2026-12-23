// A library without Python in it, for ctypes.
#include <stdarg.h>
#include <stdint.h>
double mixed(int8_t a, double b, int64_t c, float d) { return a + b + c + d; }
struct pair { int a; double b; };
struct one { double a; };
struct pair swap(struct pair p, struct one o) { return (struct pair){(int)p.b, p.a + o.a}; }
double total(int n, ...) { va_list l; double sum = 0; va_start(l, n); while (n--) sum += va_arg(l, double); va_end(l); return sum; }
