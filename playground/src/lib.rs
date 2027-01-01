//! The compiler as a WebAssembly module: source text in, a WebAssembly program or errors out.
use vantc::{driver::*, fmt, lower::Opts, wasm};

static mut RESULT: Vec<u8> = Vec::new();
fn give(kind: u8, b: Vec<u8>) -> u32 {
    let mut r = vec![kind]; r.extend(b);
    let n = r.len() as u32;
    // SAFETY: WebAssembly has one thread here, and the page copies the result before the next call.
    unsafe { *(&raw mut RESULT) = r }
    n
}
#[unsafe(no_mangle)]
pub extern "C" fn input(n: usize) -> *mut u8 { let mut v = Vec::<u8>::with_capacity(n.max(1)); let p = v.as_mut_ptr(); std::mem::forget(v); p }
#[unsafe(no_mangle)]
pub extern "C" fn result() -> *const u8 { unsafe { (*(&raw const RESULT)).as_ptr() } }
/// # Safety
/// `p` must come from `input(n)` and hold `n` bytes.
unsafe fn text(p: *mut u8, n: usize) -> String { String::from_utf8_lossy(&unsafe { Vec::from_raw_parts(p, n, n.max(1)) }).into_owned() }

/// Compile a program. The result starts with 1 (a WebAssembly program) or 0 (errors as text).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compile(p: *mut u8, n: usize) -> u32 {
    let src = unsafe { text(p, n) };
    let mut l = load("main.vant", src, Target::Wasm, vec![], &|_| None);
    l.check_all();
    let errors = |l: &Loaded| l.ck.diags.iter().filter(|d| !d.warning).take(6).map(|d| l.ck.src.render(d, false)).collect::<Vec<_>>().join("\n");
    if l.failed() { let e = errors(&l); return give(0, e.into_bytes()) }
    if l.main_fn().is_none() && l.exports().is_empty() { return give(0, b"The program has no `fn main()`.".to_vec()) }
    let m = l.lower(Opts { checks: true, tests: false, wasm: true, memprof: false, separate: false });
    if l.failed() { let e = errors(&l); return give(0, e.into_bytes()) }
    match wasm::emit(&m) { Ok(b) => give(1, b), Err(e) => give(0, e.into_bytes()) }
}
/// # Safety
/// See `compile`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn format(p: *mut u8, n: usize) -> u32 {
    let src = unsafe { text(p, n) };
    match fmt::format(&src) { Ok(t) => give(1, t.into_bytes()), Err(e) => give(0, e.into_bytes()) }
}
