# Roadmap

What is done, and what comes next, in order. Dates are not promised.

## Done in 0.1

- Language core: types, generics, traits, enums, patterns, closures, errors, contracts, tests
- Ownership checks, views, shared ownership, read-only closures for threads
- Three code generators, own linker for Windows, WebAssembly output
- Standard library: files, time, random numbers, JSON, threads, network, HTTP, processes, regular expressions, checksums
- Command line, packages from folders and Git, formatter, documentation, language server, agent server, profiler, memory report
- Benchmarks against Rust and C, with raw results
- This website, built with Vant

## Next

1. Linux: a standard library on top of system calls, and the same tests
2. Trait objects and closures that can be stored
3. Checking generic functions without using them
4. Channels, then async functions with structured lifetimes
5. Functions that run at compile time
6. Debug information for stepping through a program
7. The experiment: how often do AI models get a program right the first time in Vant, Rust, Go, Python and C++, and with how many tokens

## Later

- The compiler written in Vant, checked by comparing its output with the Rust version
- **Phantom**, a browser engine for agents written in Vant: network, HTML and DOM first, then JavaScript, layout and pictures. Nothing of Phantom exists yet.
