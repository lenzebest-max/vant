#include <stdio.h>
#include <stdlib.h>
typedef struct Tree { struct Tree *left, *right; } Tree;
static Tree *build(int depth) { Tree *t = malloc(sizeof(Tree)); if (depth == 0) t->left = t->right = NULL; else { t->left = build(depth - 1); t->right = build(depth - 1); } return t; }
static long long count(const Tree *t) { return 1 + (t->left ? count(t->left) : 0) + (t->right ? count(t->right) : 0); }
static void drop(Tree *t) { if (!t) return; drop(t->left); drop(t->right); free(t); }
int main(void) {
    int max = 18;
    Tree *s = build(max + 1); printf("stretch %lld\n", count(s)); drop(s);
    Tree *l = build(max);
    for (int d = 4; d < 19; d += 2) { int times = 1 << (max - d + 4); long long total = 0; for (int i = 0; i < times; i++) { Tree *t = build(d); total += count(t); drop(t); } printf("%d trees of depth %d: %lld\n", times, d, total); }
    printf("long %lld\n", count(l)); drop(l);
}
