/* kernels.c: fixed compute kernels for native against WASM. One kernel per run: kernels <name> <repetitions>.
 * Each repetition prints "K <name> <rep> <ms> <checksum>". The checksum must be equal on every build and engine (the driver checks it).
 * No libc function does the work of a kernel (the libc of the two sides differs); only malloc, memcpy and memset are the subject of their own kernels. */
#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}

static uint64_t lcg_state = 88172645463325252ull;
static inline uint64_t lcg(void) {
  lcg_state = lcg_state * 6364136223846793005ull + 1442695040888963407ull;
  return lcg_state >> 11;
}

/* fib: call and return */
static uint32_t fib(uint32_t n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
static uint64_t k_fib(void) {
  volatile uint32_t n = 37;
  return fib(n);
}

/* sha256 over 32 MiB */
static const uint32_t K256[64] = {
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74,
    0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d,
    0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e,
    0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
#define ROR(x, n) (((x) >> (n)) | ((x) << (32 - (n))))
static void sha256_block(uint32_t *h, const uint8_t *p) {
  uint32_t w[64], a, b, c, d, e, f, g, hh;
  for (int i = 0; i < 16; i++) w[i] = (uint32_t)p[4 * i] << 24 | (uint32_t)p[4 * i + 1] << 16 | (uint32_t)p[4 * i + 2] << 8 | p[4 * i + 3];
  for (int i = 16; i < 64; i++) {
    uint32_t s0 = ROR(w[i - 15], 7) ^ ROR(w[i - 15], 18) ^ (w[i - 15] >> 3);
    uint32_t s1 = ROR(w[i - 2], 17) ^ ROR(w[i - 2], 19) ^ (w[i - 2] >> 10);
    w[i] = w[i - 16] + s0 + w[i - 7] + s1;
  }
  a = h[0]; b = h[1]; c = h[2]; d = h[3]; e = h[4]; f = h[5]; g = h[6]; hh = h[7];
  for (int i = 0; i < 64; i++) {
    uint32_t S1 = ROR(e, 6) ^ ROR(e, 11) ^ ROR(e, 25), ch = (e & f) ^ (~e & g), t1 = hh + S1 + ch + K256[i] + w[i];
    uint32_t S0 = ROR(a, 2) ^ ROR(a, 13) ^ ROR(a, 22), mj = (a & b) ^ (a & c) ^ (b & c), t2 = S0 + mj;
    hh = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
  }
  h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
}
static uint64_t k_sha256(void) {
  size_t n = 32u << 20;
  uint8_t *buf = malloc(n);
  for (size_t i = 0; i < n; i++) buf[i] = (uint8_t)(i * 2654435761u >> 24);
  uint32_t h[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
  for (size_t i = 0; i + 64 <= n; i += 64) sha256_block(h, buf + i);
  free(buf);
  return ((uint64_t)h[0] << 32) | h[1];
}

/* sort: 3M uint32, own quicksort with insertion sort for short ranges */
static void isort(uint32_t *a, long lo, long hi) {
  for (long i = lo + 1; i <= hi; i++) {
    uint32_t v = a[i];
    long j = i - 1;
    while (j >= lo && a[j] > v) { a[j + 1] = a[j]; j--; }
    a[j + 1] = v;
  }
}
static void qsort32(uint32_t *a, long lo, long hi) {
  while (hi - lo > 16) {
    uint32_t x = a[lo], y = a[(lo + hi) / 2], z = a[hi];
    uint32_t p = x < y ? (y < z ? y : (x < z ? z : x)) : (x < z ? x : (y < z ? z : y));
    long i = lo, j = hi;
    while (i <= j) {
      while (a[i] < p) i++;
      while (a[j] > p) j--;
      if (i <= j) { uint32_t t = a[i]; a[i] = a[j]; a[j] = t; i++; j--; }
    }
    if (j - lo < hi - i) { qsort32(a, lo, j); lo = i; } else { qsort32(a, i, hi); hi = j; }
  }
  isort(a, lo, hi);
}
static uint64_t k_sort(void) {
  long n = 3000000;
  uint32_t *a = malloc(n * sizeof(uint32_t));
  lcg_state = 12345;
  for (long i = 0; i < n; i++) a[i] = (uint32_t)lcg();
  qsort32(a, 0, n - 1);
  uint64_t s = 0;
  for (long i = 0; i < n; i += 997) s = s * 31 + a[i];
  for (long i = 1; i < n; i++) if (a[i - 1] > a[i]) s ^= 0xdeadbeef;
  free(a);
  return s;
}

/* matmul: 448 x 448 doubles, ikj */
static uint64_t k_matmul(void) {
  int n = 448;
  double *a = malloc(n * n * sizeof(double)), *b = malloc(n * n * sizeof(double)), *c = calloc(n * n, sizeof(double));
  lcg_state = 7;
  for (int i = 0; i < n * n; i++) { a[i] = (lcg() % 1000) / 1000.0; b[i] = (lcg() % 1000) / 1000.0; }
  for (int i = 0; i < n; i++)
    for (int k = 0; k < n; k++) {
      double aik = a[i * n + k];
      for (int j = 0; j < n; j++) c[i * n + j] += aik * b[k * n + j];
    }
  double s = 0;
  for (int i = 0; i < n * n; i += 13) s += c[i];
  free(a); free(b); free(c);
  return (uint64_t)(s * 1000.0);
}

/* nbody: sqrt and double arithmetic only */
typedef struct { double x, y, z, vx, vy, vz, m; } Body;
static uint64_t k_nbody(void) {
  Body b[5] = {{0, 0, 0, 0, 0, 0, 39.47841760435743}, {4.84, -1.16, -0.10, 0.606, 2.81, -0.02, 0.037}, {8.34, 4.12, -0.4, -1.01, 1.82, 0.008, 0.011},
               {12.89, -15.11, -0.22, 1.08, 0.868, -0.01, 0.0017}, {15.37, -25.9, 0.179, 0.979, 0.594, -0.034, 0.002}};
  for (long step = 0; step < 1500000; step++) {
    for (int i = 0; i < 5; i++)
      for (int j = i + 1; j < 5; j++) {
        double dx = b[i].x - b[j].x, dy = b[i].y - b[j].y, dz = b[i].z - b[j].z;
        double d2 = dx * dx + dy * dy + dz * dz;
        double mag = 0.01 / (d2 * __builtin_sqrt(d2));
        b[i].vx -= dx * b[j].m * mag; b[i].vy -= dy * b[j].m * mag; b[i].vz -= dz * b[j].m * mag;
        b[j].vx += dx * b[i].m * mag; b[j].vy += dy * b[i].m * mag; b[j].vz += dz * b[i].m * mag;
      }
    for (int i = 0; i < 5; i++) { b[i].x += 0.01 * b[i].vx; b[i].y += 0.01 * b[i].vy; b[i].z += 0.01 * b[i].vz; }
  }
  return (uint64_t)((b[0].x + b[1].y + b[2].z) * 1e6) & 0xffffffffffull;
}

/* regex: the matcher of Kernighan and Pike (. * ^ $) over 6 MB of text lines, 6 patterns */
static int matchhere(const char *re, const char *t);
static int matchstar(int c, const char *re, const char *t) {
  do { if (matchhere(re, t)) return 1; } while (*t != '\0' && (*t++ == c || c == '.'));
  return 0;
}
static int matchhere(const char *re, const char *t) {
  if (re[0] == '\0') return 1;
  if (re[1] == '*') return matchstar(re[0], re + 2, t);
  if (re[0] == '$' && re[1] == '\0') return *t == '\0';
  if (*t != '\0' && (re[0] == '.' || re[0] == *t)) return matchhere(re + 1, t + 1);
  return 0;
}
static int match(const char *re, const char *t) {
  if (re[0] == '^') return matchhere(re + 1, t);
  do { if (matchhere(re, t)) return 1; } while (*t++ != '\0');
  return 0;
}
static uint64_t k_regex(void) {
  static const char *pats[] = {"fo*b", "a.*z$", "^qu.*ick", "x*yz", "abc.*def", "th.*he"};
  size_t n = 6u << 20;
  char *text = malloc(n + 1);
  lcg_state = 99;
  for (size_t i = 0; i < n; i++) { uint64_t r = lcg() % 40; text[i] = r < 26 ? 'a' + r : (r < 36 ? ' ' : '\n'); }
  text[n] = 0;
  uint64_t hits = 0;
  for (char *p = text; *p;) {
    char *e = strchr(p, '\n');
    if (!e) e = p + strlen(p);
    char save = *e;
    *e = 0;
    for (int k = 0; k < 6; k++) hits += match(pats[k], p) ? (k + 1) : 0;
    *e = save;
    p = save ? e + 1 : e;
  }
  free(text);
  return hits;
}

/* hashmap: open addressing, 2^22 slots of 16 bytes (64 MiB), 1.5M inserts and 3M lookups: cache and TLB misses */
static uint64_t k_hashmap(void) {
  size_t slots = 1u << 22;
  uint64_t *tab = calloc(slots * 2, sizeof(uint64_t));
  lcg_state = 4242;
  uint64_t s = 0;
  for (int i = 0; i < 1500000; i++) {
    uint64_t k = lcg() | 1, h = (k * 0x9E3779B97F4A7C15ull) >> 42;
    while (tab[2 * h]) h = (h + 1) & (slots - 1);
    tab[2 * h] = k; tab[2 * h + 1] = i;
  }
  lcg_state = 4242;
  for (int i = 0; i < 3000000; i++) {
    uint64_t k = (i % 2 ? lcg() : lcg() + 17) | 1, h = (k * 0x9E3779B97F4A7C15ull) >> 42;
    while (tab[2 * h] && tab[2 * h] != k) h = (h + 1) & (slots - 1);
    if (tab[2 * h] == k) s += tab[2 * h + 1];
  }
  free(tab);
  return s;
}

/* memcpy: 1 GiB in 64 KiB blocks (cache resident) and 1 GiB in 8 MiB blocks (not), then memset */
static uint64_t k_memcpy_small(void) {
  size_t blk = 64u << 10, total = 1u << 30;
  uint8_t *a = malloc(blk * 2), *b = a + blk;
  for (size_t i = 0; i < blk; i++) a[i] = (uint8_t)i;
  for (size_t done = 0; done < total; done += blk) { memcpy(b, a, blk); a[done % blk] ^= b[(done / blk) % blk]; }
  uint64_t s = 0;
  for (size_t i = 0; i < blk; i += 4099) s += b[i];
  free(a);
  return s;
}
static uint64_t k_memcpy_big(void) {
  size_t blk = 8u << 20, total = 1u << 30;
  uint8_t *a = malloc(blk * 2), *b = a + blk;
  memset(a, 7, blk);
  for (size_t done = 0; done < total; done += blk) { memcpy(b, a, blk); a[done % blk] ^= 1; }
  uint64_t s = 0;
  for (size_t i = 0; i < blk; i += 65537) s += b[i];
  free(a);
  return s;
}

/* malloc: churn of 4096 live blocks of 16 to 1500 bytes, 3M replacements */
static uint64_t k_malloc(void) {
  void *pool[4096] = {0};
  lcg_state = 31337;
  uint64_t s = 0;
  for (long i = 0; i < 3000000; i++) {
    unsigned idx = (unsigned)(lcg() & 4095);
    free(pool[idx]);
    size_t sz = 16 + (size_t)(lcg() % 1485);
    uint8_t *p = malloc(sz);
    p[0] = (uint8_t)i; p[sz - 1] = (uint8_t)(i >> 3);
    s += p[0] + p[sz - 1];
    pool[idx] = p;
  }
  for (int i = 0; i < 4096; i++) free(pool[i]);
  return s;
}

/* atomic: fetch_add, seq_cst, one location, one thread, 50M */
static uint64_t k_atomic(void) {
  static volatile uint32_t cell;
  uint32_t acc = 0;
  for (long i = 0; i < 50000000; i++) acc += __atomic_fetch_add(&cell, (uint32_t)i, __ATOMIC_SEQ_CST);
  return acc ^ cell;
}

/* indirect: calls through a table of 16 small functions, 150M */
#define DEFF(n, e) static __attribute__((noinline)) uint32_t f##n(uint32_t x) { return (e); }
DEFF(0, x + 1) DEFF(1, x * 3) DEFF(2, x ^ 0x55) DEFF(3, x - 7) DEFF(4, (x << 1) | 1) DEFF(5, x + (x >> 3)) DEFF(6, x * 5 + 1) DEFF(7, x ^ (x >> 5))
DEFF(8, x + 11) DEFF(9, x * 7) DEFF(10, x ^ 0xaa) DEFF(11, x - 13) DEFF(12, (x << 2) | 3) DEFF(13, x + (x >> 2)) DEFF(14, x * 9 + 5) DEFF(15, x ^ (x >> 7))
static uint64_t k_indirect(void) {
  static uint32_t (*volatile tab[16])(uint32_t) = {f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15};
  uint32_t x = 1;
  for (long i = 0; i < 150000000; i++) x = tab[(x >> 3) & 15](x);
  return x;
}

/* div64: 64-bit division and remainder with varying divisors, 60M (WASM adds a divide-by-zero and an overflow check) */
static uint64_t k_div64(void) {
  uint64_t s = 0;
  int64_t x = 0x7fffffffffffull;
  for (long i = 1; i <= 60000000; i++) {
    int64_t d = (i & 1023) + 3;
    s += (uint64_t)(x / d) + (uint64_t)(x % (d + 1));
    x += i * 7;
  }
  return s;
}

/* bitops: popcount, clz, ctz, 200M */
static uint64_t k_bitops(void) {
  uint64_t x = 0x123456789abcdefull, s = 0;
  for (long i = 0; i < 200000000; i++) {
    s += __builtin_popcountll(x) + __builtin_clzll(x | 1) + __builtin_ctzll(x | (1ull << 63));
    x = x * 6364136223846793005ull + 1442695040888963407ull;
  }
  return s;
}

/* strlen-like byte loop and memchr by hand over 64 MiB: simple loops that LLVM vectorizes natively */
static uint64_t k_bytes(void) {
  size_t n = 64u << 20;
  uint8_t *p = malloc(n);
  for (size_t i = 0; i < n; i++) p[i] = (uint8_t)(i * 31 + (i >> 9));
  uint64_t s = 0;
  for (int r = 0; r < 4; r++)
    for (size_t i = 0; i < n; i++) s += p[i] ^ (uint8_t)r;
  free(p);
  return s;
}

typedef struct { const char *name; uint64_t (*fn)(void); } Kernel;
static const Kernel KERNELS[] = {{"fib", k_fib}, {"sha256", k_sha256}, {"sort", k_sort}, {"matmul", k_matmul}, {"nbody", k_nbody}, {"regex", k_regex},
                                 {"hashmap", k_hashmap}, {"memcpy_small", k_memcpy_small}, {"memcpy_big", k_memcpy_big}, {"malloc", k_malloc},
                                 {"atomic", k_atomic}, {"indirect", k_indirect}, {"div64", k_div64}, {"bitops", k_bitops}, {"bytes", k_bytes}};

int main(int argc, char **argv) {
  if (argc < 2) {
    for (unsigned i = 0; i < sizeof KERNELS / sizeof *KERNELS; i++) printf("%s\n", KERNELS[i].name);
    return 0;
  }
  int reps = argc > 2 ? atoi(argv[2]) : 3;
  for (unsigned i = 0; i < sizeof KERNELS / sizeof *KERNELS; i++) {
    if (strcmp(argv[1], KERNELS[i].name)) continue;
    for (int r = 0; r < reps; r++) {
      double t0 = now_ms();
      uint64_t sum = KERNELS[i].fn();
      double t1 = now_ms();
      printf("K %s %d %.3f %016llx\n", argv[1], r, t1 - t0, (unsigned long long)sum);
      fflush(stdout);
    }
    return 0;
  }
  fprintf(stderr, "unknown kernel %s\n", argv[1]);
  return 2;
}
