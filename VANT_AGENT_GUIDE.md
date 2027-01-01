# Agent guide

For AI agents that write Vant. Read this once; it covers the whole language. Vant is not Rust, Go or Python, so check the differences below before you rely on habits from them.

## Work loop

1. `vant ai outline` shows all types and signatures of the project. Read single definitions with `vant ai context NAME`, which includes the signatures of what they use.
2. Before you use a library function, look at its signature: `vant ai std` lists modules, `vant ai std std.fs` prints one, and `vant ai std core` prints the built-in names.
3. After each edit, run `vant check --json`. Every diagnostic has a code, a position and often a `fix` with exact edits. `vant fix` applies them all.
4. `vant test --json` runs tests. `vant ai impact NAME` lists the tests that reach a changed function.
5. `vant fmt` at the end.

`vant mcp` offers the same over the Model Context Protocol, with the tools `check`, `fix`, `outline`, `symbol`, `context`, `impact`, `type_at`, `test`, `std` and `explain`.

## The language on one page

```vant
import std.fs
import std.json { Json }
import std.json

const LIMIT: int = 100

struct Item {
    name: str
    price: f64
    count: int = 1
}
enum Command {
    add(item: Item)
    remove(name: str)
    list
}
trait Priced {
    fn total(self) -> f64
    fn label(self) -> str = "{self.total():.2}"
}
impl Priced for Item {
    fn total(self) -> f64 = self.price * self.count as f64
}

struct Cart { items: List[Item] }
impl Cart {
    fn new() -> Cart = Cart(items: [])
    fn apply(mut self, own c: Command) -> ()! {
        match move c {
            .add(item) => {
                if self.items.len >= LIMIT { fail "the cart is full" }
                self.items.push(item)
            }
            .remove(name) => {
                let i = self.items.find(|x| x.name == name) else { fail "no item `{name}`" }
                let _ = self.items.remove(i)
            }
            .list => { for i, x in self.items { print("{i}: {x.name} {x.label()}") } }
        }
    }
}
fn largest[T: Ord](xs: List[T]) -> view T {
    var best = 0
    for i, x in xs { if x > xs[best] { best = i } }
    xs[best]
}
fn load(path: str) -> Json! = json.parse(fs.read(path)?)

fn main() -> ()! {
    var cart = Cart.new()
    cart.apply(.add(Item("rope", 2.5, count: 4)))?
    cart.apply(.list)?
    print(largest([3, 9, 4]))
    let config = load("config.json") ?? Json.null
    print(config.get("name").as_text() ?? "no name")
}

test "total" { assert Item("a", 2.0, count: 3).total() == 6.0 }
```

## Rules that differ from other languages

- No semicolons. No parentheses around conditions. Braces are required.
- Type arguments use square brackets: `List[int]`, `Map[str, int]`, `fn f[T: Ord](x: T)`.
- Logic is `and`, `or`, `not`. `!` after a value unwraps it.
- Create structs by calling them: `Item("rope", 2.5)` or `Item(name: "rope", price: 2.5)`. Enum variants are lower case: `Command.list`, or `.list` where the type is known.
- Parameters are borrowed. There is no `&`. Say `mut` in the signature **and** at the call: `fill(mut list)`. Methods need no `mut` at the call.
- To keep a borrowed value, write `.copy()`. To take it over, declare the parameter `own`.
- `let` cannot change; use `var`.
- Optional values are `T?`, with `.some(x)` and `none`. Errors are `T!`, created with `fail "message"`, passed on with `?`. `??` gives a fallback for both.
- Return an optional with `.some(x)`, or plain `x` when the type is known.
- Text is indexed by byte: `s[i]` is a `u8`, `s[a..b]` is a slice. Loop over characters with `for c in s`, and `for i, c in s` gives byte positions.
- Braces in text insert values. Write `\{` and `\}` for real braces, or use `r"..."`.
- `.len` is a field of lists, maps and text, not a method.
- Maps: `m[key] = v`, `m.get(key)` returns an optional, `m[key] += 1` starts at 0, `for k, v in m`.
- Every whole number is `int` unless you need something else. Convert with `as`.
- Closures: `|x| x + 1`. Keep one with `let f = |x: int| x + 1`; it may read but not change its surroundings. Closures cannot be returned or stored in structs.
- Views and slices cannot be stored in structs or lists. Store copies or indices.
- There is no `null`, no exceptions, no inheritance, no async, no macros and no trait objects. Use an enum where you would use a trait object.

## Common errors

| Code | What to do |
|---|---|
| E0301 value used after it was moved | use `.copy()` where it was given away, or reorder |
| E0302 borrowed, but must be owned | add `.copy()` or make the parameter `own` |
| E0303 cannot be changed | declare `var`, or `mut` for a parameter; add `mut` at the call |
| E0304 changed while a view is in use | finish with the view first, or copy it |
| E0206 match does not cover every case | add the listed cases or `_ =>` |
| E0207 ignored error | `?`, `??`, `match`, or `let _ =` |

`vant explain CODE` prints the full text.
