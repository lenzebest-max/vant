#include <stdio.h>
#include <stdint.h>
#include <string.h>
int main(void) {
    enum { n = 10 };
    int64_t p[n], q[n], s[n], sign = 1, most = 0, sum = 0;
    for (int i = 0; i < n; i++) p[i] = s[i] = i;
    for (;;) {
        if (p[0]) {
            memcpy(q, p, sizeof q);
            int64_t flips = 1;
            for (;;) {
                int64_t first = q[0], next = q[first];
                if (!next) break;
                q[first] = first;
                if (first >= 3) for (int64_t i = 1, j = first - 1; i < j; i++, j--) { int64_t t = q[i]; q[i] = q[j]; q[j] = t; }
                q[0] = next; flips++;
            }
            sum += sign * flips; if (flips > most) most = flips;
        }
        if (sign == 1) { int64_t t = p[0]; p[0] = p[1]; p[1] = t; sign = -1; } else {
            int64_t t = p[1]; p[1] = p[2]; p[2] = t; sign = 1;
            for (int i = 2; i < n; i++) {
                if (s[i]) { s[i]--; break; }
                if (i == n - 1) { printf("%lld\nPfannkuchen(%d) = %lld\n", (long long)sum, n, (long long)most); return 0; }
                s[i] = i; t = p[0]; for (int j = 0; j <= i; j++) p[j] = p[j + 1]; p[i + 1] = t;
            }
        }
    }
}
