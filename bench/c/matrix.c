#include <stdio.h>
#include <stdlib.h>
int main(void) {
    int n = 700;
    double *a = calloc(n * n, 8), *b = calloc(n * n, 8), *c = calloc(n * n, 8), trace = 0;
    for (int i = 0; i < n * n; i++) { a[i] = (i % 97) * 0.5; b[i] = (i % 89) * 0.25; }
    for (int i = 0; i < n; i++) for (int k = 0; k < n; k++) { double x = a[i * n + k]; for (int j = 0; j < n; j++) c[i * n + j] += x * b[k * n + j]; }
    for (int i = 0; i < n; i++) trace += c[i * n + i];
    printf("%.3f\n", trace);
}
