# Roadmap

What is done, and what comes next, in order. Dates are not promised.

## Done

- Language core: types, generics, traits, enums, patterns, closures, errors, contracts, tests
- Ownership checks, views, shared ownership, read-only closures for threads
- Three code generators, own linker for Windows and Linux, WebAssembly output
- Standard library: files, time, random numbers, JSON, threads, network, HTTP, processes, regular expressions, checksums
- Command line, packages from folders and Git, formatter, documentation, language server with an extension for VS Code, agent server, profiler, memory report
- Benchmarks against Rust and C, with raw results
- This website, built with Vant

## Next

1. Trait objects and closures that can be stored
2. Checking generic functions without using them
3. Channels, then async functions with structured lifetimes
4. Functions that run at compile time
5. Debug information for stepping through a program
6. The experiment: how often do AI models get a program right the first time in Vant, Rust, Go, Python and C++, and with how many tokens

## Later

- The compiler written in Vant, checked by comparing its output with the Rust version
- **Phantom**, a browser engine for agents written in Vant: network, HTML and DOM first, then JavaScript, layout and pictures. Nothing of Phantom exists yet.
