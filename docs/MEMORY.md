# Memory

Vant frees memory without a garbage collector and without manual calls. The compiler knows, for every value, which variable owns it, and frees it when that variable ends.

## Owners

Numbers, booleans, characters and types made only of them are copied freely. Everything that holds memory (text, lists, maps, and types that contain them) has exactly one owner.

```vant
fn main() {
    let a = ["one", "two"]
    let b = a               // b is the owner now
    print(b.len)
    let c = b.copy()        // two independent lists
    print("{b} {c}")
}                           // b and c are freed here
```

Using `a` after the second line is error E0301, and the message offers `.copy()` as a fix. Values are destroyed in reverse order of creation. A type can have a method `fn drop(mut self)` that runs at that moment; files, connections and threads rely on it.

## Borrowing

A parameter is borrowed unless you say otherwise. Nothing is copied, and the function cannot keep the value.

```vant
struct Log { lines: List[str] }
impl Log {
    fn size(self) -> int = self.lines.len
    fn add(mut self, line: str) { self.lines.push(line.copy()) }
    fn into_text(own self) -> str = self.lines.join("\n")
}
fn main() {
    var log = Log([])
    log.add("start")
    log.add("stop")
    print(log.size())
    print(log.into_text())
}
```

A `mut` argument must be the only access to its value during the call (E0306).

## Views

A view points into a value that someone else owns: a slice, a field, or the result of a function that returns `view T`. While a view is in use, its owner cannot change.

```vant
fn longest(words: List[str]) -> view str {
    var best = 0
    for i, w in words { if w.len > words[best].len { best = i } }
    words[best]
}
fn main() {
    let words = ["oar", "anchor", "mast"]
    let w = longest(words)
    print(w)
}
```

There are no lifetime names to write. The rule is simple: a view that a function returns is assumed to come from any of its parameters, or from `self` when there is one. A view cannot be stored in a struct or in a list; store a copy or an index.

## Shared ownership

`Shared[T]` counts its owners and frees the value with the last one. `.copy()` on it adds an owner and does not copy the value.

```vant
fn main() {
    let config = Shared.new(["fast", "small"])
    let other = config.copy()
    print("{other.get()[0]} {config.owners()}")
}
```

Shared values cannot be changed. Two `Shared` values can never form a cycle, so nothing leaks that way.

## What it costs

- Lists, maps and text keep their contents in one block each. A list of structs stores the structs side by side.
- A field of the type it belongs to, as in a tree, is put in its own block automatically.
- Small optional and enum values use spare bits instead of a separate tag where possible.
- The allocator keeps free blocks sorted by size, one set per thread. Blocks above 32 KB come straight from the operating system.

Run `vant memory file.vant` to see the number of allocations, the peak and the sizes.

## Threads

Functions that run on several threads take `sync fn`. Such a function may read the values around it and may not change them (E0307). Results come back as return values.

```vant
import std.thread

fn main() {
    let words = ["sail", "mast", "keel"]
    print(thread.map(words, |w| w.upper()))
}
```

## Unsafe

Raw pointers (`Ptr[T]`), calls into C, and `static` variables are only allowed inside `unsafe`. Everything outside such blocks is meant to be free of use after free, double free, reads of uninitialized memory, reads past the end, and data races. That claim rests on tests and review, not on a proof; please report any program that breaks it.
