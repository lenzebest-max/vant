# Guide

This guide takes you from nothing to small, complete programs. Every code block that says `vant` is compiled by the test suite.

## First program

Create a project, run it, and build a program you can give to someone else:

```
vant new hello
cd hello
vant run
vant build
```

`vant run` builds quickly and checks for arithmetic overflow. `vant build` optimizes; the result is in `build/release`. You can also run a single file with `vant run file.vant`.

```vant
fn main() {
    print("Hello, world!")
}
```

Statements end at the end of the line. There are no semicolons, and conditions need no parentheses.

## Values and types

`let` names a value. `var` names a value that can change.

```vant
fn main() {
    let name = "Nina"       // str
    let age = 41            // int, 64 bits
    let height = 1.72       // f64
    var visits = 0
    visits += 1
    print("{name}, {age}, {height:.1} m, visit {visits}")
}
```

The number types are `int` (64 bits with a sign), `i8` `i16` `i32`, `u8` `u16` `u32` `u64`, `f32` and `f64`. A smaller type widens by itself when nothing can be lost. Anything else is written with `as`, as in `x as f64`.

Inside text, braces insert a value. After a colon come the width and precision: `{x:8}` is at least 8 wide, `{x:<8}` is left-aligned, `{x:>8}` is right-aligned, `{x:04}` is filled with zeros, and `{x:.2}` has two decimals. Write `\{` for a brace.

## Functions

```vant
fn area(width: f64, height: f64) -> f64 = width * height

fn describe(count: int, what: str = "item") -> str {
    if count == 1 { return "one {what}" }
    "{count} {what}s"
}

fn main() {
    print(area(2.0, 3.0))
    print(describe(3))
    print(describe(1, what: "ship"))
}
```

A function with one expression uses `=`. In a block, the last expression is the result.

## Lists, maps and sets

```vant
fn main() {
    var ships = ["Vasa", "Mary Rose"]
    ships.push("Kronan")
    for i, ship in ships { print("{i}: {ship}") }

    var built: Map[str, int] = [:]
    built["Vasa"] = 1628
    print(built.get("Vasa") ?? 0)
    built["visits"] += 1        // a missing number counts as 0

    var seen = Set[int]()
    print(seen.add(3))          // true: it was new

    let evens = (0..10).filter(|n| n % 2 == 0)
    print(evens[1..3])          // a slice: [2, 4]
}
```

`0..10` stops before 10, and `0..=10` includes it. Reading `list[i]` outside the list stops the program with a message; `list.get(i)` returns an optional value.

## Values that may be missing

`T?` holds a value or `none`.

```vant
fn first_long(words: List[str]) -> str? {
    for w in words { if w.len > 4 { return .some(w.copy()) } }
    none
}

fn main() {
    let words = ["sea", "wind", "harbour"]
    if let w = first_long(words) { print(w) }
    print(first_long([]) ?? "nothing")
    let w = first_long(words) else { return }
    print(w.len)
}
```

## Errors

`T!` holds a value or an error. `?` passes an error on to the caller. An ignored error is a compile error.

```vant
import std.fs

fn load_total(path: str) -> int! {
    var total = 0
    for line in fs.read(path)?.lines() { total += int.parse(line)? }
    if total < 0 { fail "the total is negative" }
    total
}

fn main() {
    match load_total("numbers.txt") {
        .ok(n) => print("total {n}")
        .err(e) => print("could not add: {e}")
    }
}
```

`main` may itself return `()!`. Then an error ends the program with exit code 1. `value!` unwraps and stops the program on failure; keep it for cases that cannot happen.

## Structs, enums and methods

```vant
struct Point {
    x: f64
    y: f64 = 0.0
}
impl Point {
    fn add(self, other: Point) -> Point = Point(self.x + other.x, self.y + other.y)
    fn move_by(mut self, dx: f64) { self.x += dx }
}

enum Event {
    key(code: int)
    click(at: Point)
    quit
}
fn name(e: Event) -> str {
    match e {
        .key(13) => "enter"
        .key(code) => "key {code}"
        .click(p) => "click at {p.x}"
        .quit => "quit"
    }
}

fn main() {
    var p = Point(1.0) + Point(x: 2.0, y: 5.0)
    p.move_by(1.0)
    print(p)
    print(name(Event.click(p)))
}
```

Printing, `==` and `.copy()` work for every type without writing anything. Operators call methods: `+` calls `add`, and `-`, `*`, `/`, `%` call `sub`, `mul`, `div`, `rem`. Comparison with `<` needs a method `less`.

## Who owns what

A value has one owner. Passing it to a function lends it. Read [Memory](MEMORY.md) for the whole story; this is most of it:

| You write | It means |
|---|---|
| `fn f(x: T)` | read only, the caller keeps it |
| `fn f(mut x: T)` | may change it; the call is `f(mut value)` |
| `fn f(own x: T)` | takes it; the caller can no longer use it |
| `-> view T` | returns a part of an argument without copying |
| `x.copy()` | makes an independent copy |

## Tests

```vant
fn double(n: int) -> int = n * 2

test "double" {
    assert double(4) == 8
}
```

`vant test` runs every test of the project, and `vant test name` runs those whose names contain the word. When an `assert` with a comparison fails, it shows both sides.

## Files and packages

A project has a `vant.toml` and its code in `src`. `src/geo/shapes.vant` is the module `geo.shapes`:

```
import geo.shapes
import geo.shapes { Circle }
```

Names marked `private` stay inside their file. Add a package from a folder or from Git with `vant add name --path ../name` or `vant add name --git https://...`. The exact Git version is kept in `vant.lock`.

## Finding problems

- `vant check` reports errors without building, in a few milliseconds
- `vant fix` applies the fixes the compiler is sure about
- `vant profile` shows where time goes (Windows)
- `vant memory` counts allocations
- `vant inspect` lists the largest functions in the program
- `vant explain E0304` explains an error code
