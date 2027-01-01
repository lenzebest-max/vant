use std::{path::{Path, PathBuf}, process::exit};
use vantc::{build, driver::*, lower::Opts};
fn main() {
    let t = std::thread::Builder::new().stack_size(256 << 20).spawn(real).unwrap();
    t.join().unwrap_or_else(|_| exit(70));
}
fn real() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let file = PathBuf::from(&a[1]);
    let p = a.iter().find_map(|x| x.strip_prefix("--profile=")).and_then(build::Profile::parse).unwrap_or(build::Profile::Release);
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let text = std::fs::read_to_string(&file).unwrap();
    let mut l = load(&file.to_string_lossy(), text, Target::Windows, &|m| { let p = dir.join(m.replace('.', "/")).with_extension("vant"); std::fs::read_to_string(&p).ok().map(|t| (p.to_string_lossy().into_owned(), t)) });
    l.check_all();
    for d in l.ck.diags.iter().take(30) { eprintln!("{}", l.ck.src.render(d, false)) }
    if l.failed() { exit(1) }
    if a[0] == "check" { return }
    let m = l.lower(Opts { checks: p.checks(), tests: false, wasm: false, memprof: false });
    for d in l.ck.diags.iter().filter(|d| !d.warning).take(30) { eprintln!("{}", l.ck.src.render(d, false)) }
    if l.failed() { exit(1) }
    let out = match build::llvm(&m, Target::Windows, p, false, &dir.join("out"), &file.file_stem().unwrap().to_string_lossy(), false, a.iter().any(|x| x == "--asm")) { Ok(o) => o, Err(e) => { eprintln!("{e}"); exit(1) } };
    let exe = dir.join("out").join(file.with_extension("exe").file_name().unwrap());
    std::fs::write(&exe, &out.exe).unwrap();
    let r = std::process::Command::new(&exe).args(a.iter().skip(2).filter(|x| !x.starts_with("--"))).status().unwrap();
    exit(r.code().unwrap_or(1))
}
