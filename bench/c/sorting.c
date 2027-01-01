#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
static int cmp(const void *a, const void *b) { int64_t x = *(const int64_t *)a, y = *(const int64_t *)b; return (x > y) - (x < y); }
int main(void) {
    int64_t x = 12345, n = 5000000, *xs = malloc(n * 8), h = 0;
    for (int64_t i = 0; i < n; i++) { x = (x * 48271 + 11) % 2147483647; xs[i] = x; }
    qsort(xs, n, 8, cmp);
    for (int64_t i = 0; i < n; i += 500000) h = (h * 31 + xs[i]) % 1000000007;
    printf("%lld\n", (long long)h);
}
