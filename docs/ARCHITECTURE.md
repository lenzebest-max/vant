# Inside the compiler

The compiler is one Rust crate in `compiler/` with about 7,000 lines. The same library is used by the command line, the language server, the agent server and, compiled to WebAssembly, by the playground on the website.

## Steps

| Step | File | Result |
|---|---|---|
| read words | `lexer.rs` | tokens, including the parts inside text |
| parse | `parser.rs` | syntax tree (`ast.rs`) |
| collect and check | `program.rs`, `check.rs`, `call.rs` | typed tree (`tast.rs`), one copy per set of type arguments |
| ownership | `own.rs` | errors about moves, views and aliases |
| lower | `lower.rs`, `layout.rs` | a small structured code (`ir.rs`) with explicit frees |
| generate | `llvm.rs`, `clif.rs`, `wasm.rs` | machine code or WebAssembly |
| link | `link.rs` | a finished program for Windows or Linux |

`driver.rs` connects the steps. `diag.rs` holds the messages and the automatic fixes.

## Three code generators

- **Cranelift** makes quick builds for `run` and `test`. Functions are compiled in parallel.
- **LLVM** makes optimized builds. The compiler writes LLVM text and calls `opt` and `llc`.
- **WebAssembly** is written directly, without other tools. That is why the compiler can run in a page.

All three start from the same code, and the same test programs run on each of them.

## Why programs are small

Vant writes the executable file itself. It contains no C runtime. The few functions needed from Windows come from system libraries that are always loaded. Programs for Linux use system calls only and depend on no library at all; a page of assembly in `linux/start.s` starts the program and its threads. The standard library is Vant source that is compiled with your program, and only the functions you use are included. Files are reproducible: the same source gives the same bytes.

## Runtime

There is no separate runtime. Memory allocation, text, lists, maps and printing are in `std/core.vant`, and each system has a file such as `std/os_windows.vant` for the rest. On Linux the mathematical functions come from `std/os_math.vant`. Memory comes from one allocator per thread, with a list of free blocks for each size.

## Tests

| Command | What it checks |
|---|---|
| `node tests/run.mjs` | programs and their output, and programs that must fail with given errors at given lines |
| `node tests/wasm.mjs` | the same programs and all samples of the website as WebAssembly |
| `node tests/run.mjs --target linux` | the same programs as Linux programs, started in WSL |
| `node tests/math.mjs` | the mathematical functions for Linux against those of Windows |
| `node tests/docs.mjs` | every code block in the documentation compiles |
| `node tests/servers.mjs`, `node tests/editor.cjs` | the agent server, the language server and the VS Code extension |
| `node tests/robust.mjs` | the formatter never changes meaning; damaged programs never crash the compiler |
| `vant test site` | the website builder |
