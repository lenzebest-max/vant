# Benchmarks

The programs are in `bench/`, one folder for each language. Each version uses the same algorithm, and all of them must print the same result. `bench/results.json` has every single measurement.

## How it is measured

- Time is the whole run of the program, from start to exit, including the start itself (about 12 ms on the test machine, most of it Windows creating the process).
- The languages take turns, so changes in processor speed affect all of them. The reported time is the middle of 11 runs.
- Peak memory is what Windows reports for the process.
- All compilers produce code for the same processor level, x86-64-v2, with their highest usual optimization and link-time optimization. The exact flags are in the results file.

## Where Vant wins

- **Binary trees**, by a factor of about four. Vant's allocator handles small blocks without a system call or a lock. Rust and C use the allocator of Windows here. With another allocator, such as mimalloc, both would be much faster. Read this as a result about default allocators, not about compilers.
- **Fannkuch and N-body** against C, by a small margin. GCC and LLVM make different choices here; against Rust, which also uses LLVM, the difference is small.
- **Program size and build time**, because there is no C runtime and no separate linker.

## Where Vant loses

- **Sorting**: Rust's sort is faster. Vant uses a quicksort without unpredictable branches for numbers and a merge sort for everything else. C's `qsort` is slower than both because it calls a function for each comparison.
- **Word count, memory**: `text.words()` makes a list of all words first, and Rust's version walks through them one at a time. Vant needs about four times as much memory there.
- **Spectral norm**: Rust is a few percent faster.

There is no C version of the word count, because C has no hash map in its library.

## A check on Linux

The tree result depends on the system's allocator, so three programs were also run on Linux, in WSL on the same computer (Debian, GCC 14.2.0, the middle of 7 runs, no Rust):

| Program | Vant | C |
|---|---:|---:|
| Binary trees | 403 ms | 781 ms |
| Fannkuch | 96 ms | 122 ms |
| Sorting | 123 ms | 573 ms |

With the allocator of glibc, the lead in the tree benchmark shrinks from four times to less than two.

## Conditions of the published numbers

The published run was made while the computer was in use, limited to 4 threads at below-normal priority. All programs ran under the same limits. Run `node bench/run.mjs` to repeat it on your machine.
