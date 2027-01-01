# Limitations

Vant 0.2 is young. This page says what is missing or weak. If something here bothers you, it is known; if something is not here, please open an issue.

## Language

- No async functions and no channels. Parallel work uses `thread.each` and `thread.map`.
- No trait objects. Use an enum for values of different types.
- Closures can be passed and kept in a `let`, but not returned or stored in structs and lists.
- Views cannot be stored in structs or lists.
- Constants are computed from literals, operators, lists and structs. Functions do not run at compile time.
- A generic function is only checked for the types it is used with. An unused one gets warning W0502.
- No macros, no inline assembly, no explicit SIMD types, no custom allocators.

## Compiler and tools

- Windows x64 and Linux x64 are tested with the same programs. WebAssembly output is too, except for files, processes, threads and the network. macOS and ARM are not started.
- Optimized builds need the LLVM tools `opt` and `llc`. Without them Vant uses its built-in code generator, and programs are larger and slower.
- WebAssembly output is not optimized by Vant; the browser does that.
- `vant debug` does not exist yet, because programs carry no debug information.
- `vant check` checks the whole program every time. That takes milliseconds for small projects. There is no incremental checking for large ones, and none has been measured.
- The profiler works on Windows only and samples the main thread only.
- There is no package registry. Packages come from folders and Git.
- Profile-guided optimization is not available.

## Library

- HTTPS uses the TLS of Windows, so on Linux `std.http` can only load `http://` addresses. The server handles one request at a time and is meant for local tools.
- On Linux, names are looked up by asking the name server directly, for IPv4 addresses only. Programs read their arguments and environment from `/proc`.
- No databases, images, compression, graphics, GPU or tensors.
- `std.regex` always finishes in linear time but is not tuned for speed, and it has no Unicode classes.
- `lower` and `upper` change the letters A to Z only.

## Safety

- The ownership rules are tested with programs that must fail and with thousands of damaged programs, but they are not proven. A hole in them is a bug.
- Very deep recursion ends the program without a helpful message.
- Overflow is only checked in the dev profile.

## Claims we do not make

- Vant is not faster than Rust or C in general. See [Benchmarks](BENCHMARKS.md) for where it wins and where it loses.
- Nobody has measured yet whether AI models write correct Vant more often than other languages. The design aims for that; the experiment is on the [roadmap](ROADMAP.md).
- The compiler is written in Rust, not in Vant.
