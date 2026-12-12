#include <cstdio>
int main() {
    try {
        throw 42;
    } catch (int x) {
        std::printf("caught %d\n", x);
    }
    return 0;
}
