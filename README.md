<p align="center">
  <img src="docs/images/flags.svg" width="520" alt="Four signal flags that spell Vant">
</p>

<h1 align="center">Vant</h1>

<p align="center">
  A small, fast programming language for people, and for the AI that writes code with them.<br>
  <a href="https://lenzebest-max.github.io/vant/"><b>Website and playground</b></a> &nbsp;|&nbsp;
  <a href="docs/GUIDE.md">Guide</a> &nbsp;|&nbsp;
  <a href="docs/SPEC.md">Reference</a> &nbsp;|&nbsp;
  <a href="VANT_AGENT_GUIDE.md">Agent guide</a> &nbsp;|&nbsp;
  <a href="docs/LIMITATIONS.md">Limitations</a>
</p>

<p align="center">
  <a href="https://github.com/lenzebest-max/vant/actions/workflows/test.yml"><img src="https://github.com/lenzebest-max/vant/actions/workflows/test.yml/badge.svg" alt="Test status"></a>
</p>

```vant
struct Ship {
    name: str
    built: int
}

fn oldest(ships: List[Ship]) -> str? {
    if ships.len == 0 { return none }
    var best = 0
    for i, ship in ships {
        if ship.built < ships[best].built { best = i }
    }
    .some(ships[best].name.copy())
}

fn main() {
    let fleet = [Ship("Vasa", 1628), Ship("Mary Rose", 1511)]
    print("The oldest is {oldest(fleet) ?? "nobody"}")
}

test "an empty fleet" {
    assert oldest([]) == none
}
```

- **Memory safe without a garbage collector.** Each value has one owner and is freed when that owner ends. There are no lifetime names to write.
- **Small programs.** A complete Hello World for Windows is 4.5 KB. Vant writes the executable itself, without a C runtime or an outside linker.
- **Fast.** Optimized programs run close to Rust and C; see the [numbers](#speed), including the ones Vant loses. A development build of the same programs takes about 25 ms.
- **Errors with fixes.** Most messages come with an edit that `vant fix` can apply.
- **Made for agents.** Signatures, context, affected tests and errors are available as JSON and over MCP.
- **One tool.** `vant` builds, tests, formats, profiles, documents and manages packages.

[![The Vant website: signal flags in the wind, beside a program that runs in the page](docs/images/site.png)](https://lenzebest-max.github.io/vant/)

The website is written in Vant. Its flags are a cloth simulation in Vant compiled to WebAssembly, its pages come from a generator in Vant, and the playground runs the real compiler in your browser.

## Status

Vant is at version 0.2. It is a working language with tests, and it is too young for production.

| | |
|---|---|
| **Works** | The language core, ownership checks, three code generators (LLVM, Cranelift, WebAssembly), the standard library, packages, formatter, language server, MCP server, on Windows x64 and Linux x64. The profiler works on Windows. |
| **Missing** | macOS and ARM, HTTPS on Linux, async and channels, trait objects, closures that can be stored, a debugger |
| **Planned** | A compiler written in Vant, and [Phantom](docs/ROADMAP.md), a browser engine for agents. Work on both has not started. |

[Limitations](docs/LIMITATIONS.md) has the full list.

## Install

**Windows:** download the zip from [Releases](https://github.com/lenzebest-max/vant/releases/latest), unpack it, and add the folder to your `PATH`. The program is not signed, so Windows may ask before it runs.

**Linux:** download the `tar.gz` from the same page, unpack it, and put `vant` in a folder of your `PATH`. It needs no other libraries, and neither do the programs it builds.

**From source**, with [Rust](https://rustup.rs):

```
cargo install --git https://github.com/lenzebest-max/vant vantc
```

Optimized builds use the LLVM tools. Install them with `rustup component add llvm-tools`, or set `VANT_LLVM` to a folder that contains `opt` and `llc`. Without them, Vant uses its built-in code generator. `vant doctor` shows what it found.

```
vant new hello
cd hello
vant run
vant build
```

**VS Code:** download the `.vsix` file from the release page and run `code --install-extension` with it. It shows errors and fixes while you type. See [editors/vscode](editors/vscode).

## A short tour

**Ownership.** Functions borrow their arguments. `mut` may change one, and `own` takes it.

```vant
fn count(words: List[str]) -> int = words.len
fn add(mut words: List[str], word: str) { words.push(word.copy()) }
fn finish(own words: List[str]) -> str { words.join(" ") }

fn main() {
    var words = ["all", "hands"]
    add(mut words, "on deck")
    print(count(words))
    print(finish(words))
    // Using `words` here would be a compile error.
}
```

**Patterns and errors.** A `match` covers every case. `T!` is a value or an error, and `?` passes the error on.

```vant
enum Shape {
    circle(radius: f64)
    rect(width: f64, height: f64)
}

fn area(shape: Shape) -> f64 {
    match shape {
        .circle(r) => 3.14159 * r * r
        .rect(w, h) => w * h
    }
}

fn parse_shape(text: str) -> Shape! {
    let parts = text.words()
    match parts.len {
        1 => Shape.circle(f64.parse(parts[0])?)
        2 => Shape.rect(f64.parse(parts[0])?, f64.parse(parts[1])?)
        _ => fail "expected one or two numbers"
    }
}

fn main() -> ()! {
    print("{area(parse_shape("2.0 3.5")?):.1}")
}
```

**Threads without data races.** A function that runs on several threads may read its surroundings and cannot change them.

```vant
import std.thread

fn is_prime(n: int) -> bool {
    var d = 2
    while d * d <= n {
        if n % d == 0 { return false }
        d += 1
    }
    n > 1
}

fn main() {
    let found = thread.map((0..200000), |n| is_prime(n))
    print(found.filter(|yes| yes).len)
}
```

**Contracts and tests** are part of the language.

```vant
fn share(total: int, people: int) -> int
    requires people > 0
    ensures result * people <= total
{
    total / people
}

test "shares are rounded down" { assert share(10, 3) == 3 }
```

## Speed

Middle of 11 runs in milliseconds, for the whole program. Lower is better, and the best of each row is bold.

| Program | Vant | Rust | C | Vant memory | Rust memory |
|---|---:|---:|---:|---:|---:|
| Binary trees | **459** | 1,978 | 1,853 | 25 MB | 41 MB |
| Fannkuch | **109** | 123 | 129 | 9 MB | 9 MB |
| Mandelbrot | **184** | **184** | 192 | 9 MB | 9 MB |
| Word count | **180** | **180** | – | 157 MB | 41 MB |
| Matrix product | 63 | 63 | **60** | 19 MB | 19 MB |
| N-body | 201 | **198** | 245 | 9 MB | 9 MB |
| Spectral norm | 175 | **163** | 176 | 9 MB | 9 MB |
| Sorting | 131 | **107** | 593 | 73 MB | 73 MB |

| Hello World | Vant | Rust | C |
|---|---:|---:|---:|
| Size | 4.5 KB | 251.5 KB | 19.5 KB |
| Optimized build | 139 ms | 2,501 ms | 299 ms |
| Development build | 23 ms | 219 ms | 159 ms |

Three things to know before you quote these:

- The tree benchmark measures memory allocators. Vant brings its own; the Rust and C programs use the default one of Windows. On Linux, where the default allocator is faster, the lead over C is about two times instead of four.
- Vant needs almost four times as much memory as Rust for the word count, and it sorts more slowly.
- The run was limited to 4 threads at below-normal priority, on a computer in use (Ryzen 5 7500X3D, Windows 11, rustc 1.99.0, GCC 16.2.0).

[Benchmarks](docs/BENCHMARKS.md) explains the method. The programs and every single measurement are in [`bench/`](bench), and `node bench/run.mjs` repeats the run.

## For AI agents

Give your agent [VANT_AGENT_GUIDE.md](VANT_AGENT_GUIDE.md), which covers the whole language, and connect the server:

```
claude mcp add vant -- vant mcp
```

| Command | Answer |
|---|---|
| `vant ai outline` | every type and signature of the project |
| `vant ai context NAME` | one definition and the signatures it uses |
| `vant ai impact NAME` | what a change affects, and which tests reach it |
| `vant check --json` | errors with positions and ready-made edits |

Whether models really make fewer mistakes in Vant than in other languages has not been measured yet. That experiment is on the [roadmap](docs/ROADMAP.md).

## In this repository

| Folder | Contents |
|---|---|
| `compiler/` | the compiler and the `vant` tool, in Rust |
| `std/` | the standard library, in Vant |
| `site/` | the website, in Vant |
| `playground/` | the compiler as WebAssembly |
| `bench/` | benchmarks in Vant, Rust and C |
| `tests/` | programs, expected errors, and the test scripts |
| `editors/` | the extension for VS Code |
| `docs/` | [guide](docs/GUIDE.md), [reference](docs/SPEC.md), [memory](docs/MEMORY.md), [how the compiler works](docs/ARCHITECTURE.md), [decisions](docs/DECISIONS.md) |

Build and test it:

```
cargo build --release
node tests/run.mjs
node tests/wasm.mjs
node tests/docs.mjs
```

The code blocks in this file are compiled by the last command.

Vant is not related to the Vant component library for Vue. The fonts of the website, [Familjen Grotesk](https://github.com/Familjen-Sthlm/Familjen-Grotesk) and [Sometype Mono](https://github.com/googlefonts/sometype-mono), use the [SIL Open Font License](site/assets/fonts-license.txt).

## License

[MIT](LICENSE)
