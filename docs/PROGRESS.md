# Progress

Working notes for whoever continues this project, so that nothing depends on memory. The [roadmap](ROADMAP.md) has the order of work, and [Limitations](LIMITATIONS.md) has what is missing.

## State on 2027-01-01

Phase by phase, against the original plan:

| Phase | State |
|---|---|
| Specification, grammar, decisions | done for 0.1 |
| Front end, types, ownership | done for 0.1 |
| Code generation and linking | done for Windows x64 and WebAssembly |
| Standard library | first version |
| Tools, packages, editor server, agent server | first version; no editor extension and no installer |
| Benchmarks against Rust and C | done, to be repeated on an idle computer |
| Website and documentation | done for 0.1 |
| Linux, macOS, ARM | not started, except a linker for Linux files |
| Async, channels, compile-time functions, trait objects | not started |
| Experiment on how well AI models write Vant | not started |
| Compiler written in Vant | not started |
| Phantom browser engine and Phantom Studio | not started |

## Commands

```
cargo build --release
node tests/run.mjs --vant target/release/vant.exe --profile dev
node tests/run.mjs --vant target/release/vant.exe --profile release
node tests/wasm.mjs target/release/vant.exe
node tests/docs.mjs target/release/vant.exe
node tests/servers.mjs target/release/vant.exe
node tests/robust.mjs target/release/vant.exe 600
```

Website: `cargo build --release -p playground --target wasm32-unknown-unknown`, then `vant run site PATH_TO_VANT`, then copy `playground.wasm` into `site/dist`. The contents of `site/dist` are the branch `gh-pages`.

## Next steps

1. `std/os_linux.vant` on system calls, then run `tests/run.mjs` under Linux
2. An editor extension that starts `vant lsp`
3. Repeat the benchmarks on an idle computer and replace `bench/results.json`
4. The first stage of Phantom: addresses, an HTML tokenizer and a document tree, tested against the public html5lib tests
