#include <stdio.h>
int main(void) {
    int n = 1000; long long total = 0;
    for (int y = 0; y < n; y++) for (int x = 0; x < n; x++) {
        double cr = 2.0 * x / n - 1.5, ci = 2.0 * y / n - 1.0, r = 0, i = 0; int k = 0;
        while (k < 200 && r * r + i * i <= 4.0) { double t = r * r - i * i + cr; i = 2.0 * r * i + ci; r = t; k++; }
        total += k;
    }
    printf("%lld\n", total);
}
