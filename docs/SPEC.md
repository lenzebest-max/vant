# Language reference

This describes Vant 0.1 as the compiler implements it. The [guide](GUIDE.md) is easier to start with.

## Source text

Files are UTF-8 and end in `.vant`. Comments start with `//`, and documentation comments with `///`. A statement ends at the end of its line. It continues on the next line when:

- a bracket is still open, or the line ends with an operator or a comma
- the next line starts with `??`, or with `.name` and is indented deeper than the start of the statement

Names have one fixed form. Types are `UpperCamel` with at least two characters, a single capital letter is a type parameter, constants may be `UPPER_CASE`, and everything else is `lower_case`.

## Keywords

`and as assert break const continue else ensures enum export extern fail false fn for if impl import in let match move mut none not or own private requires return self static struct sync test trait true unsafe var view while`

## Literals

| Form | Examples |
|---|---|
| whole numbers | `42`, `1_000_000`, `0xFF`, `0b1010` |
| numbers with a fraction | `1.5`, `2.5e-3` |
| characters | `'a'`, `'\n'`, `'\u{1F6A2}'` |
| text | `"Hi {name}"`, escapes `\n \t \r \0 \e \" \\ \{ \} \x41 \u{E9}` |
| raw text | `r"C:\temp"`, `r#"with "quotes""#` |
| text blocks | `"""` on its own lines; the indentation of the closing quotes is removed |
| lists | `[1, 2, 3]`, `[0 repeat 100]`, `(0..5)` |
| maps | `["a": 1]`, empty `[:]` |
| tuples | `(1, "a")`, accessed as `pair.0` |

## Types

| Type | Meaning |
|---|---|
| `int`, `i8` to `i32`, `u8` to `u64` | whole numbers; `int` has 64 bits |
| `f32`, `f64` | floating point |
| `bool`, `char`, `str` | truth value, Unicode character, UTF-8 text |
| `List[T]`, `Map[K, V]`, `Set[T]` | growing collections; a map keeps its insertion order |
| `Array[T, N]` | exactly N values, stored in place |
| `T?`, `T!` | optional value, value or `Error` |
| `(A, B)`, `()` | tuple, nothing |
| `fn(A, mut B) -> C`, `sync fn(A)` | functions; only as parameter types |
| `Shared[T]`, `Ptr[T]` | counted owner, raw pointer |

## Grammar

```
file      = { import | item }
import    = "import" name { "." name } [ "{" name { "," name } "}" ]
item      = [ "private" ] ( function | struct | enum | trait | impl | constant | test | extern )
function  = [ "export" ] "fn" name [ "[" T [ ":" trait ] { "," ... } "]" ] "(" params ")" [ "->" [ "view" ] type ]
            { ( "requires" | "ensures" ) expr } ( "=" expr | block )
param     = [ "mut" | "own" ] name [ ":" type [ "=" expr ] ]
struct    = "struct" Name [ "[" T { "," T } "]" ] "{" { name ":" type [ "=" expr ] } "}"
enum      = "enum" Name [ ... ] "{" { name [ "(" fields ")" ] } "}"
trait     = "trait" Name "{" { function } "}"
impl      = "impl" [ trait "for" ] type "{" { function } "}"
constant  = ( "const" | "static" ) name ":" type "=" expr
test      = "test" text block
extern    = "extern" text "{" { "fn" name "(" params ")" [ "->" type ] } "}"

statement = ( "let" | "var" ) pattern [ ":" type ] "=" expr [ "else" block ]
          | place ( "=" | "+=" | "-=" | ... ) expr
          | "while" condition block | "for" [ name "," ] [ "mut" | "own" ] pattern "in" ( expr | range ) block
          | "return" [ expr ] | "break" | "continue" | "fail" expr | "assert" expr | expr
condition = expr | "let" pattern "=" expr
expr      = "if" condition block [ "else" ( block | if ) ] | "match" [ "mut" | "move" ] expr "{" { arm } "}"
          | "unsafe" block | closure | operators
arm       = pattern [ "if" expr ] "=>" ( expr | block )
pattern   = "_" | name | literal | literal ".." literal | "." variant [ "(" patterns ")" ] | "(" patterns ")" | pattern "|" pattern
closure   = "|" [ name [ ":" type ] { "," ... } ] "|" ( expr | block )
```

## Operators

From loosest to tightest:

| Operators | Meaning |
|---|---|
| `??` | value or fallback |
| `or` | the right side runs only when needed |
| `and` | |
| `not` | |
| `== != < <= > >=` | cannot be chained |
| `\|`, `^`, `&` | bits |
| `<< >>` | shifts; the count wraps at the width |
| `+ - +% -%` | `%` forms wrap around |
| `* / % *%` | whole division rounds toward zero; use `.modulo` for a result that is never negative |
| `as` | conversion |
| `- ~` | negation, bit inversion |
| `? ! . () []` | pass on, unwrap, member, call, index |

## Arithmetic

Overflow stops the program in the dev profile and wraps in release profiles. Division by zero, an index out of range and a failed contract always stop the program, with exit code 101 and a message that names the line. Conversions from a fraction to a whole number cut off the fraction and stay within the limits of the target type.

## Functions and generics

Parameters are borrowed by default; see [Memory](MEMORY.md). Arguments can be named. Parameters with defaults can be left out. Type parameters are inferred at each call, and every combination of types is compiled separately. A bound such as `[T: Ord]` names a trait. Built-in bounds are `Ord`, `Num`, `Copy`, `Show`, `Eq` and `Hash`.

Methods with special meaning:

| Method | Used by |
|---|---|
| `add sub mul div rem` | `+ - * / %` |
| `less`, `equals` | `< <= > >=`, `== !=` |
| `show` or `show_into` | `print` and text |
| `next(mut self) -> T?` | `for` |
| `drop(mut self)` | the end of a value |
| `copy(self)` | `.copy()` |

## Contracts

`requires` is checked when a function starts and `ensures` before it returns, where `result` is the returned value. Both are active in every profile.

## Modules

A file is a module, named after its path below `src`. All names are public unless marked `private`. `import a.b` makes `b` available as a prefix, and `import a.b { Name }` imports single names. Names in `core` need no import.

## Programs for the web

`vant build file.vant --target wasm` writes a WebAssembly module. `export fn` makes a function callable from the page. The module imports `env_write`, `env_now`, `env_wall` and `env_exit`, and math functions when they are used. `site/web/page.js` in the repository is a working example.
