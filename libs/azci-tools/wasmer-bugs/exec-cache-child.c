// The child of exec-cache.c: prints its tag and ends. The tag is "A" or "B" (-DTAG='"A"'); both files have the same length.
#include <stdio.h>

int main(void) {
    fputs(TAG "\n", stdout);
    return 0;
}
