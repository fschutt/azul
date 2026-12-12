#include <sys/mman.h>
int main(void) {
    static char b[4096];
    return posix_madvise(b, sizeof b, POSIX_MADV_DONTNEED);
}
