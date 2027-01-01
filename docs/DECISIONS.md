# Decisions

The choices that shape Vant, what they cost, and what was left out.

## Newlines end statements

Fewer tokens and nothing to forget. The cost is a rule about when a line continues, which is written down in the [reference](SPEC.md).

## Borrowing without marks

Go and Swift hide copies, and Rust marks each borrow with `&`. In Vant a parameter is borrowed unless it says `mut` or `own`. Reading code stays quiet, and the two cases that matter to a caller are visible: `mut` appears at the call as well. The cost is that `own` parameters are only visible in the signature; the compiler explains them when a moved value is used again.

## Views instead of lifetimes

Rust can store references in structs, and pays with lifetime parameters. Vant does not let a view be stored, so no lifetime ever has to be written. Programs that need stored references use indices or copies. This is the largest loss of expressive power in the language, and it was taken on purpose.

## One way to write each thing

Names have a fixed form, type arguments always use square brackets, there is one kind of text and one formatter without options. Less choice means less to decide, for people and for models.

## Square brackets for types

`List[int]` can be parsed without knowing what the names mean. `List<int>` cannot always.

## Errors are values

`T!` has a fixed error type with a message and a code. Typed errors were left out: most programs print or pass on errors, and a fixed type removes conversions. When the kind of failure matters, return an enum.

## Copies are visible

Anything that allocates a copy says `.copy()`. Printing and comparing are automatic, because they have one obvious meaning.

## Generic code is checked when used

Like C++ templates and Zig, and unlike Rust. It keeps the compiler small and the signatures short. The cost is that mistakes in an unused generic function are found late; a warning points at such functions.

## Own linker

Calling the system linker takes longer than compiling a small program and needs Visual Studio or MinGW on the machine. Writing the executable directly took about 500 lines and made small, reproducible files easy.

## LLVM through text

The compiler calls `opt` and `llc` as programs instead of linking the LLVM library. Builds are somewhat slower, but the compiler stays small, builds in under a minute and works without LLVM.

## Overflow is checked while developing

Checks stay on in `run` and `test`, and release builds wrap, as in Rust. Index checks and contracts are always on.
