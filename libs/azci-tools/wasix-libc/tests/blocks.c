/* fix: 0063 | red: differs
 * The blocks of a file, as du counts them. A small file and one of some hundred kilobytes, without holes, and synced: a disk may count late. */
#include "t.h"
static void show(const char *n, int size) { char b[4096]; memset(b, 'x', sizeof b); int f = open(n, O_CREAT | O_WRONLY, 0644); for (int i = 0; i < size; i += sizeof b) write(f, b, size - i < (int)sizeof b ? size - i : (int)sizeof b); fsync(f); close(f); struct stat s; stat(n, &s); printf("%s: %d bytes, %s kilobytes on disk, blocks of %d\n", n, (int)s.st_size, s.st_blocks * 512 >= size && s.st_blocks * 512 <= size + 8192 ? "enough" : "wrong", (int)s.st_blksize); }
int main(void) { show("empty", 0); show("small", 10); show("large", 300000); struct stat s; stat("/dev/null", &s); printf("device: %d blocks\n", (int)s.st_blocks); return 0; }
