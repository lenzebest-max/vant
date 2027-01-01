//! The `vant` command.
use std::{fs, io::Write as _, path::{Path, PathBuf}, process::{Command, exit}, time::Instant};
use vantc::{ai, build::{self, Profile}, clif, diag::{EXPLAIN, js}, driver::*, fmt, ir, link, lower::Opts, project::{self, Project, show_path}};
mod mcp;
mod lsp;
#[cfg(windows)]
mod prof;

const HELP: &str = "\
Vant: a small, fast, safe language.

Usage: vant <command> [file or project] [options]

  new NAME         create a project            add NAME --path DIR | --git URL
  init             make this folder a project  remove NAME, update
  run [ARGS]       build and run               check      find errors, build nothing
  build            make an optimized program   fix        apply automatic fixes
  test [FILTER]    run tests                   fmt        format the source
  bench            time a program              lint       show warnings
  doc [MODULE]     show documentation          explain CODE
  profile          find slow functions         memory     measure allocations
  inspect          show code size and layout   optimize   compare build profiles
  ai QUERY         answers for agents          doctor     check this installation
  mcp, lsp         servers for agents, editors clean      remove build results

Options:
  --profile P      dev, release, speed, size, memory (run and test: dev, build: release)
  --release        the same as --profile release
  --target T       windows, linux, wasm
  --native         use all features of this processor
  --json           machine-readable output
  -o FILE          where to write the program
";

pub struct Args { pub cmd: String, pub pos: Vec<String>, pub rest: Vec<String>, opts: Vec<(String, String)> }
impl Args {
    pub fn has(&self, n: &str) -> bool { self.opts.iter().any(|o| o.0 == n) }
    pub fn get(&self, n: &str) -> Option<&str> { self.opts.iter().find(|o| o.0 == n).map(|o| o.1.as_str()) }
}
fn main() {
    // Deeply nested programs need more stack than the default; memory is only used when touched.
    let t = std::thread::Builder::new().stack_size(256 << 20).spawn(real).unwrap();
    if t.join().is_err() { eprintln!("this is a bug in the compiler; please report it with the source file"); exit(70) }
}
pub fn die(m: impl std::fmt::Display) -> ! { eprintln!("error: {m}"); exit(1) }
fn parse() -> Args {
    let mut a = Args { cmd: String::new(), pos: vec![], rest: vec![], opts: vec![] };
    let mut it = std::env::args().skip(1).peekable();
    a.cmd = it.next().unwrap_or_default();
    while let Some(x) = it.next() {
        if x == "--" { a.rest.extend(it.by_ref()); break }
        if a.cmd == "run" && !a.pos.is_empty() { a.rest.push(x); continue }
        if let Some(n) = x.strip_prefix("--").or(if x == "-o" { Some("out") } else { None }) {
            let (n, v) = match n.split_once('=') { Some((n, v)) => (n.to_string(), v.to_string()), None => (n.to_string(), if matches!(n, "profile" | "target" | "out" | "path" | "git" | "runs" | "filter" | "layout" | "html") { it.next().unwrap_or_else(|| die(format!("--{n} needs a value"))) } else { String::new() }) };
            if !matches!(n.as_str(), "profile" | "release" | "dev" | "target" | "native" | "json" | "out" | "path" | "git" | "runs" | "filter" | "check" | "lib" | "ir" | "asm" | "size" | "layout" | "affected" | "llvm" | "window" | "time" | "help" | "version" | "html") { die(format!("unknown option --{n}; see `vant help`")) }
            a.opts.push((n, v));
        } else { a.pos.push(x) }
    }
    a
}

/// What to work on: a single file or a project.
pub struct Unit { pub file: PathBuf, pub name: String, pub out: PathBuf, pub proj: Option<Project> }
pub fn unit(arg: Option<&str>) -> Result<Unit, String> {
    let p = PathBuf::from(arg.unwrap_or("."));
    if p.extension().is_some_and(|e| e == "vant") {
        if !p.is_file() { return Err(format!("{} does not exist", p.display())) }
        let full = fs::canonicalize(&p).unwrap_or(p.clone());
        let h = full.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        // A file inside a project can use the project's modules and dependencies.
        let proj = full.parent().and_then(project::find_root).map(|r| Project::load(&r)).transpose()?;
        let proj = match proj { Some(mut x) => { x.resolve(false)?; Some(x) } None => None };
        return Ok(Unit { name: p.file_stem().unwrap().to_string_lossy().into(), out: std::env::temp_dir().join("vant").join(format!("{h:016x}")), file: p, proj });
    }
    let root = project::find_root(&fs::canonicalize(&p).map_err(|_| format!("{} does not exist", p.display()))?).ok_or("no vant.toml here or in a parent folder; name a .vant file, or create a project with `vant new NAME`")?;
    let root = { let s = root.to_string_lossy(); PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)) };
    let mut proj = Project::load(&root)?; proj.resolve(false)?;
    let f = ["main.vant", "lib.vant"].iter().map(|f| root.join("src").join(f)).find(|f| f.is_file()).ok_or("the project has neither src/main.vant nor src/lib.vant")?;
    Ok(Unit { file: f, name: proj.name.clone(), out: root.join("build"), proj: Some(proj) })
}
impl Unit {
    fn read(&self, m: &str) -> Option<(String, String)> {
        let near = self.file.parent().unwrap_or(Path::new("")).join(m.replace('.', "/")).with_extension("vant");
        fs::read_to_string(&near).ok().map(|t| (show_path(&near), t)).or_else(|| self.proj.as_ref().and_then(|p| p.module(m)))
    }
    /// Load and check. With `all`, modules that nothing imports are included too.
    pub fn load(&self, target: Target, all: bool, edit: Option<&dyn Fn(&str) -> Option<String>>) -> Result<Loaded, String> {
        let text = |p: String, t: String| -> (String, String) { let t = edit.and_then(|e| e(&p)).unwrap_or(t); (p, t) };
        let main = fs::read_to_string(&self.file).map_err(|e| format!("cannot read {}: {e}", self.file.display()))?;
        let (mp, main) = text(show_path(&self.file), main);
        let mut extra = vec![];
        if let (true, Some(p)) = (all && self.out.ends_with("build"), &self.proj) {
            for (base, pre) in [("src", ""), ("tests", "tests.")] {
                let b = p.root.join(base); let mut dirs = vec![b.clone()];
                while let Some(d) = dirs.pop() {
                    let mut es: Vec<_> = fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).collect(); es.sort();
                    for e in es {
                        if e.is_dir() { dirs.push(e) } else if e.extension().is_some_and(|x| x == "vant") && e != self.file {
                            let m = format!("{pre}{}", e.strip_prefix(&b).unwrap().with_extension("").to_string_lossy().replace(['/', '\\'], "."));
                            let t = fs::read_to_string(&e).map_err(|x| format!("cannot read {}: {x}", e.display()))?;
                            let (p, t) = text(show_path(&e), t); extra.push((m, p, t));
                        }
                    }
                }
            }
        }
        let mut l = load(&mp, main, target, extra, &|m| self.read(m).map(|(p, t)| text(p, t)));
        l.ck.record = edit.is_some();
        l.check_all();
        Ok(l)
    }
}
pub fn show(l: &Loaded, json: bool) -> bool {
    let bad = l.failed();
    if json {
        let d: Vec<String> = l.ck.diags.iter().map(|d| l.ck.src.json(d)).collect();
        println!("{{\"ok\":{},\"diagnostics\":[{}]}}", !bad, d.join(",\n"));
    } else {
        use std::io::IsTerminal;
        let c = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        for d in l.ck.diags.iter().filter(|d| !bad || !d.warning).take(20) { eprintln!("{}", l.ck.src.render(d, c)) }
        let n = l.ck.diags.iter().filter(|d| !d.warning).count();
        if n > 0 { eprintln!("{n} error{}", if n == 1 { "" } else { "s" }) }
    }
    bad
}
fn profile(a: &Args, def: Profile) -> Profile {
    if let Some(p) = a.get("profile") { return Profile::parse(p).unwrap_or_else(|| die(format!("unknown profile `{p}`; use dev, release, speed, size or memory"))) }
    if a.has("release") { Profile::Release } else if a.has("dev") { Profile::Dev } else { def }
}
fn target(a: &Args) -> Target { match a.get("target") { None => if cfg!(windows) { Target::Windows } else { Target::Linux }, Some("windows") => Target::Windows, Some("linux") => Target::Linux, Some("wasm") => Target::Wasm, Some(t) => die(format!("unknown target `{t}`; use windows, linux or wasm")) } }
fn hash(parts: &[&[u8]]) -> u64 { let mut h = 0xcbf29ce484222325u64; for p in parts { for c in p.chunks(8) { let mut b = [0; 8]; b[..c.len()].copy_from_slice(c); h = (h ^ u64::from_le_bytes(b)).wrapping_mul(0x9E3779B97F4A7C15); h ^= h >> 29 } h = h.wrapping_add(p.len() as u64 + 1) } h }

pub struct Built { pub exe: PathBuf, pub syms: link::Symbols, pub names: Vec<String>, pub size: usize, pub secs: f64, pub cached: bool }
#[derive(Default)]
pub struct How { pub tests: bool, pub memprof: bool, pub fresh: bool, pub separate: bool }
pub fn make(a: &Args, u: &Unit, l: &mut Loaded, p: Profile, h: How) -> Result<Built, String> {
    let t0 = Instant::now();
    let tg = target(a);
    if !h.tests && l.main_fn().is_none() && (tg != Target::Wasm || l.exports().is_empty()) { return Err("the program has no `fn main()`".into()) }
    let mut use_llvm = p != Profile::Dev || a.has("llvm") || tg == Target::Linux;
    if use_llvm && tg == Target::Windows && build::llvm_dir().is_none() {
        eprintln!("note: LLVM was not found, so the built-in code generator is used; the program will be larger and slower (see `vant doctor`)");
        use_llvm = false;
    }
    let exe_name = format!("{}{}{}", u.name, if h.tests { "-tests" } else { "" }, match tg { Target::Windows => ".exe", Target::Wasm => ".wasm", _ => "" });
    let dir = u.out.join(format!("{}{}", p.name(), match tg { Target::Linux if cfg!(windows) => "-linux", Target::Wasm => "-wasm", _ => "" }));
    let exe = a.get("out").filter(|_| !h.tests).map(PathBuf::from).unwrap_or(dir.join(&exe_name));
    // Nothing to do when neither the sources nor the compiler changed.
    let mut parts: Vec<&[u8]> = vec![env!("CARGO_PKG_VERSION").as_bytes()];
    let me = std::env::current_exe().ok().and_then(|e| fs::metadata(e).ok()).and_then(|m| m.modified().ok()).map(|t| format!("{t:?}")).unwrap_or_default();
    let flags = format!("{me} {p:?} {tg:?} {} {} {} {} {}", a.has("native"), h.tests, h.memprof, use_llvm, a.get("filter").unwrap_or(""));
    parts.push(flags.as_bytes());
    for f in &l.ck.src.files { parts.push(f.module.as_bytes()); parts.push(f.text.as_bytes()) }
    let key = format!("{:016x}", hash(&parts));
    let stamp = dir.join(format!("{exe_name}.key"));
    if !h.fresh && a.get("out").is_none() && exe.is_file() && fs::read_to_string(&stamp).is_ok_and(|s| s == key) { return Ok(Built { size: fs::metadata(&exe).map_or(0, |m| m.len() as usize), exe, syms: vec![], names: vec![], secs: t0.elapsed().as_secs_f64(), cached: true }) }
    let m = l.lower(Opts { checks: p.checks(), tests: h.tests, wasm: tg == Target::Wasm, memprof: h.memprof, separate: h.separate });
    if l.failed() { show(l, a.has("json")); exit(1) }
    let gui = a.has("window") || u.proj.as_ref().is_some_and(|p| p.gui);
    let (bytes, syms) = if tg == Target::Wasm { (vantc::wasm::emit(&m)?, vec![]) } else if use_llvm { let o = build::llvm(&m, tg, p, a.has("native"), &dir, &u.name, gui, a.has("asm"))?; (o.exe, o.syms) } else { clif::compile(&m, tg, gui)? };
    fs::create_dir_all(exe.parent().unwrap_or(Path::new("."))).and_then(|_| fs::create_dir_all(&dir)).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    fs::write(&exe, &bytes).map_err(|e| format!("cannot write {}: {e} (is the program still running?)", exe.display()))?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)); }
    let _ = fs::write(&stamp, &key);
    Ok(Built { exe, names: names(&m), syms, size: bytes.len(), secs: t0.elapsed().as_secs_f64(), cached: false })
}
fn names(m: &ir::Module) -> Vec<String> { m.funcs.iter().map(|f| f.name.clone()).collect() }
pub fn sym_name(s: &str, names: &[String]) -> String { s.strip_prefix('f').and_then(|n| n.split('.').next()).and_then(|n| n.parse::<usize>().ok()).and_then(|i| names.get(i)).cloned().unwrap_or(s.into()) }
pub fn kb(n: usize) -> String { if n < 10240 { format!("{:.1} KB", n as f64 / 1024.0) } else if n < 1 << 20 { format!("{} KB", n / 1024) } else { format!("{:.1} MB", n as f64 / 1048576.0) } }
fn abs(p: &Path) -> PathBuf { if p.is_absolute() { p.into() } else { std::env::current_dir().unwrap_or_default().join(p) } }

fn real() {
    let a = parse();
    if a.has("help") || matches!(a.cmd.as_str(), "" | "help" | "-h" | "--help") { print!("{HELP}"); return }
    if a.has("version") || matches!(a.cmd.as_str(), "version" | "-V" | "--version") { println!("vant {}", env!("CARGO_PKG_VERSION")); return }
    if let Err(e) = command(&a) { if a.has("json") { println!("{{\"ok\":false,\"error\":{}}}", js(&e)); exit(1) } die(e) }
}
fn command(a: &Args) -> Result<(), String> {
    let first = a.pos.first().map(|s| s.as_str());
    let open = |all: bool| -> Result<(Unit, Loaded), String> { let u = unit(first)?; let l = u.load(target(a), all, None)?; Ok((u, l)) };
    match a.cmd.as_str() {
        "new" => { let n = first.ok_or("usage: vant new NAME")?; let d = Path::new(n); project::create(d, &d.file_name().unwrap_or_default().to_string_lossy(), a.has("lib"))?; println!("created {n}\n  cd {n}\n  vant {}", if a.has("lib") { "test" } else { "run" }); }
        "init" => { let d = std::env::current_dir().map_err(|e| e.to_string())?; project::create(&d, &d.file_name().unwrap_or_default().to_string_lossy(), a.has("lib"))?; println!("created vant.toml") }
        "check" | "lint" => {
            let t0 = Instant::now(); let (_, mut l) = open(true)?; let json = a.has("json");
            // Constants are computed while generating code.
            if !l.failed() { l.lower(Opts { checks: true, tests: false, wasm: false, memprof: false, separate: false }); }
            let bad = show(&l, json);
            if bad { exit(1) }
            if !json { println!("no errors ({} files, {:.0} ms)", l.ck.src.files.iter().filter(|f| !f.is_std).count(), t0.elapsed().as_secs_f64() * 1000.0) }
            if a.cmd == "lint" && l.ck.diags.iter().any(|d| d.warning) { exit(1) }
        }
        "run" | "build" => {
            let t0 = Instant::now();
            let (u, mut l) = open(false)?; let t1 = t0.elapsed().as_secs_f64();
            if show(&l, a.has("json") && a.cmd == "build") { exit(1) }
            let b = make(a, &u, &mut l, profile(a, if a.cmd == "run" { Profile::Dev } else { Profile::Release }), How::default())?;
            if a.has("time") { eprintln!("check {:.1} ms, generate {:.1} ms{}", t1 * 1000.0, b.secs * 1000.0, if b.cached { " (unchanged)" } else { "" }) }
            if a.cmd == "build" { if a.has("json") { println!("{{\"ok\":true,\"path\":{},\"bytes\":{},\"seconds\":{:.4}}}", js(&show_path(&b.exe)), b.size, t1 + b.secs) } else { println!("{} ({}, {:.2} s{})", show_path(&b.exe), kb(b.size), t1 + b.secs, if b.cached { ", unchanged" } else { "" }) } return Ok(()) }
            drop(l);
            let s = Command::new(abs(&b.exe)).args(&a.rest).status().map_err(|e| format!("cannot start {}: {e}", b.exe.display()))?;
            exit(s.code().unwrap_or(1))
        }
        "test" => test(a)?,
        "fix" => {
            let u = unit(first)?; let mut n = 0;
            for _ in 0..5 { let l = u.load(target(a), true, None)?; let (f, k) = ai::fixes(&l); if k == 0 { break } n += k; for (i, t) in f { fs::write(&l.ck.src.files[i as usize].path, t).map_err(|e| e.to_string())? } }
            let l = u.load(target(a), true, None)?; eprintln!("applied {n} fix{}", if n == 1 { "" } else { "es" }); if show(&l, a.has("json")) { exit(1) }
        }
        "fmt" => {
            let fs_ = files(first)?; let mut changed = 0;
            for f in &fs_ { let s = fs::read_to_string(f).map_err(|e| e.to_string())?; match fmt::format(&s) { Ok(t) if t != s => { changed += 1; if a.has("check") { println!("{}", show_path(f)) } else { fs::write(f, t).map_err(|e| e.to_string())? } } Ok(_) => {} Err(e) => eprintln!("{}: {e}", show_path(f)) } }
            if a.has("check") { if changed > 0 { exit(1) } } else { println!("formatted {changed} of {} files", fs_.len()) }
        }
        "add" | "remove" | "update" => {
            let root = project::find_root(&std::env::current_dir().map_err(|e| e.to_string())?).ok_or("no vant.toml here")?;
            if a.cmd == "add" { let n = first.ok_or("usage: vant add NAME --path DIR, or --git URL")?; let (k, v) = a.get("path").map(|v| ("path", v)).or(a.get("git").map(|v| ("git", v))).ok_or("say where the package is: --path DIR or --git URL")?; project::add(&root, n, k, v)? }
            if a.cmd == "remove" { project::remove(&root, first.ok_or("usage: vant remove NAME")?)? }
            let mut p = Project::load(&root)?;
            if let Err(e) = p.resolve(a.cmd == "update") { if a.cmd == "add" { let _ = project::remove(&root, first.unwrap()); } return Err(e) }
            println!("{} dependenc{}", p.deps.len(), if p.deps.len() == 1 { "y" } else { "ies" });
        }
        "clean" => { let u = unit(first)?; if u.out.is_dir() { fs::remove_dir_all(&u.out).map_err(|e| e.to_string())? } println!("removed {}", show_path(&u.out)) }
        "explain" => { let c = first.ok_or("usage: vant explain E0301")?.to_uppercase(); match EXPLAIN.iter().find(|e| e.0 == c) { Some(e) => println!("{}: {}", e.0, e.1), None => return Err(format!("there is no error code {c}")) } }
        "doc" => {
            let m = first.unwrap_or("");
            if m.is_empty() && project::find_root(&std::env::current_dir().unwrap_or_default()).is_none() { println!("Standard library modules (vant doc NAME):\n  core"); for s in STD.iter().filter(|s| s.0 != "core" && !s.0.starts_with("os_")) { println!("  std.{}", s.0) } return Ok(()) }
            if m == "core" || m.starts_with("std.") { print!("{}", std_doc(m)?); return Ok(()) }
            let (_, l) = open(true)?; for &m in &l.user { println!("// {}\n{}", l.ck.mods[m as usize].name, ai::module(&l.ck, m, true)) }
        }
        "ai" => print!("{}", query(a)?),
        "mcp" => mcp::serve(),
        "lsp" => lsp::serve(),
        "inspect" => inspect(a)?,
        "bench" => bench(a)?,
        "optimize" => optimize(a)?,
        "memory" => {
            let (u, mut l) = open(false)?; if show(&l, false) { exit(1) }
            let b = make(a, &u, &mut l, profile(a, Profile::Release), How { memprof: true, fresh: true, ..Default::default() })?;
            exit(Command::new(abs(&b.exe)).args(&a.rest).status().map_err(|e| e.to_string())?.code().unwrap_or(1))
        }
        "profile" => {
            let (u, mut l) = open(false)?; if show(&l, false) { exit(1) }
            let b = make(a, &u, &mut l, profile(a, Profile::Release), How { fresh: true, separate: true, ..Default::default() })?;
            #[cfg(windows)] prof::run(&abs(&b.exe), &a.rest, &b.syms, &b.names, a.has("json"))?;
            #[cfg(not(windows))] { let _ = b; return Err("the profiler works on Windows only so far; use `perf` on Linux".into()) }
        }
        "debug" => return Err("source-level debugging is not available yet: the compiler does not write debug information. `vant run` already checks overflow, bounds and contracts and names the failing line".into()),
        "doctor" => {
            println!("vant {}", env!("CARGO_PKG_VERSION"));
            match build::llvm_dir() { Some(d) => println!("optimizer    {}", d.display()), None => println!("optimizer    not found: release builds need LLVM (`rustup component add llvm-tools`, or set VANT_LLVM)") }
            println!("git          {}", if Command::new("git").arg("--version").output().is_ok() { "found" } else { "not found (only needed for git dependencies)" });
            println!("linker       built in");
            let d = std::env::temp_dir().join("vant-doctor"); let _ = fs::create_dir_all(&d); let f = d.join("t.vant"); fs::write(&f, "fn main() { print(\"ok\") }\n").map_err(|e| e.to_string())?;
            let u = unit(Some(&f.to_string_lossy()))?; let t0 = Instant::now(); let mut l = u.load(target(a), false, None)?; let b = make(a, &u, &mut l, Profile::Dev, How { fresh: true, ..Default::default() })?;
            let o = Command::new(&b.exe).output().map_err(|e| e.to_string())?; println!("test program {} ({:.0} ms, {})", if o.stdout == b"ok\n" { "works" } else { "FAILED" }, t0.elapsed().as_secs_f64() * 1000.0, kb(b.size));
        }
        c => return Err(format!("unknown command `{c}`; see `vant help`")),
    }
    Ok(())
}
pub fn std_doc(m: &str) -> Result<String, String> {
    let core = m == "core";
    if !core && std_source(m.strip_prefix("std.").unwrap_or("")).is_none() { return Err(format!("there is no module `{m}`; `vant doc` lists them")) }
    let src = if core { String::new() } else { format!("import {m}\n") };
    let l = load("doc.vant", src, if cfg!(windows) { Target::Windows } else { Target::Linux }, vec![], &|_| None);
    let i = l.ck.mods.iter().position(|x| x.name == m).ok_or("module not loaded")?;
    Ok(ai::module(&l.ck, i as u32, true))
}
fn files(arg: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let p = match arg { Some(p) => PathBuf::from(p), None => project::find_root(&std::env::current_dir().map_err(|e| e.to_string())?).unwrap_or(".".into()) };
    if p.is_file() { return Ok(vec![p]) }
    let mut v = vec![]; let mut d = vec![p];
    while let Some(x) = d.pop() { for e in fs::read_dir(&x).map_err(|e| format!("{}: {e}", x.display()))?.flatten() { let p = e.path(); let n = e.file_name().to_string_lossy().into_owned(); if p.is_dir() { if !n.starts_with('.') && n != "build" && n != "target" { d.push(p) } } else if n.ends_with(".vant") { v.push(p) } } }
    v.sort(); Ok(v)
}
fn query(a: &Args) -> Result<String, String> {
    let usage = "usage: vant ai outline | symbol NAME | context NAME | impact NAME-or-FILE | type FILE:LINE:COLUMN | std [MODULE]   (add a file after the query, or run it inside a project)";
    let q = a.pos.first().ok_or(usage)?.as_str();
    answer(q, a.pos.get(1).map(|s| s.as_str()), a.pos.get(2).map(|s| s.as_str())).map_err(|e| if e.is_empty() { usage.into() } else { e })
}
pub fn answer(q: &str, arg: Option<&str>, file: Option<&str>) -> Result<String, String> {
    if q == "std" { return match arg { Some(m) => std_doc(m), None => Ok(format!("core (always available)\n{}", STD.iter().filter(|s| s.0 != "core" && !s.0.starts_with("os_")).map(|s| format!("std.{}\n", s.0)).collect::<String>())) } }
    let file = if q == "outline" { arg.or(file) } else { file };
    let at = if q == "type" { let s = arg.ok_or("")?; let mut p = s.rsplitn(3, ':'); let c: usize = p.next().and_then(|x| x.parse().ok()).ok_or("")?; let l: usize = p.next().and_then(|x| x.parse().ok()).ok_or("")?; Some((p.next().ok_or("")?.to_string(), l, c)) } else { None };
    let u = unit(at.as_ref().map(|a| a.0.as_str()).or(file))?;
    let l = u.load(if cfg!(windows) { Target::Windows } else { Target::Linux }, true, Some(&|_| None))?;
    let need = arg.ok_or("");
    Ok(match q {
        "outline" => ai::outline(&l), "symbol" => ai::symbol(&l.ck, need?), "context" => ai::context(&l.ck, need?), "impact" => ai::impact_text(&l, need?),
        "type" => {
            let (f, ln, c) = at.unwrap(); let want = show_path(Path::new(&f));
            let i = l.ck.src.files.iter().position(|x| x.path == want).ok_or("the file is not part of the program")?;
            let off = l.ck.src.files[i].lines.get(ln.max(1) - 1).copied().unwrap_or(0) + c as u32 - 1;
            let (t, d) = ai::at(&l.ck, i as u32, off);
            format!("{}{}", t.map_or("no expression here\n".into(), |(s, t)| format!("`{}`: {}\n", l.ck.src.text(s), l.ck.ty_s(t))), d.map_or(String::new(), |(_, d)| format!("{}\n{}\n", ai::name_span(&l.ck, d).map_or(String::new(), |s| l.ck.src.loc(s)), if let vantc::program::Def::Fn(f) = d { ai::signature(&l.ck, f) } else { ai::def_name(&l.ck, d) })))
        }
        _ => return Err("".into()),
    })
}
pub struct TestRun { pub name: String, pub place: String, pub ok: bool, pub ms: f64, pub out: String }
/// Run tests in one process. When a test panics, a new process continues after it.
pub fn run_tests(a: &Args, u: &Unit, l: &mut Loaded, only: Option<&dyn Fn(&str) -> bool>) -> Result<Vec<TestRun>, String> {
    let ts = l.tests();
    let ts: Vec<u32> = ts.into_iter().filter(|t| { let f = &l.ck.fns[*t as usize]; !l.ck.mods[f.module as usize].is_std && only.is_none_or(|o| o(&f.decl.name)) }).collect();
    if ts.is_empty() { return Ok(vec![]) }
    for f in 0..l.ck.fns.len() as u32 { if !ts.contains(&f) { l.ck.fns[f as usize].test = false } }
    let b = make(a, u, l, profile(a, Profile::Dev), How { tests: true, fresh: only.is_some(), ..Default::default() })?;
    let mut res: Vec<TestRun> = vec![]; let mut next = 0;
    while next < ts.len() {
        let o = Command::new(abs(&b.exe)).arg(next.to_string()).output().map_err(|e| e.to_string())?;
        let out = String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n"); let err = String::from_utf8_lossy(&o.stderr).into_owned();
        let mut cur: Option<(usize, String)> = None;
        for line in out.split_inclusive('\n') {
            if let Some(n) = line.strip_prefix("\x01begin ") { cur = Some((n.trim().parse().unwrap_or(0), String::new())) }
            else if let (Some(n), Some((i, s))) = (line.strip_prefix("\x01end "), &cur) { let ns: f64 = n.split(' ').nth(1).and_then(|x| x.trim().parse().ok()).unwrap_or(0.0); let d = &l.ck.fns[ts[*i] as usize].decl; res.push(TestRun { name: d.name.clone(), place: l.ck.src.loc(d.name_span), ok: true, ms: ns / 1e6, out: s.clone() }); next = i + 1; cur = None }
            else if let Some(c) = &mut cur { c.1 += line }
        }
        if let Some((i, s)) = cur { let d = &l.ck.fns[ts[i] as usize].decl; res.push(TestRun { name: d.name.clone(), place: l.ck.src.loc(d.name_span), ok: false, ms: 0.0, out: format!("{s}{err}") }); next = i + 1 }
        else if !o.status.success() && next < ts.len() { return Err(format!("the test program stopped with exit code {:?}\n{err}", o.status.code())) }
    }
    Ok(res)
}
fn test(a: &Args) -> Result<(), String> {
    let (path, filter) = match a.pos.first() { Some(p) if p.ends_with(".vant") || Path::new(p).join("vant.toml").is_file() => (Some(p.as_str()), a.pos.get(1).cloned()), f => (None, f.cloned()) };
    let filter = a.get("filter").map(String::from).or(filter);
    let u = unit(path)?; let mut l = u.load(target(a), true, None)?;
    if show(&l, false) { exit(1) }
    let f = filter.clone(); let only = move |n: &str| f.as_ref().is_some_and(|f| n.contains(f.as_str()));
    let r = run_tests(a, &u, &mut l, if filter.is_some() { Some(&only) } else { None })?;
    let bad = r.iter().filter(|t| !t.ok).count();
    if a.has("json") { println!("{{\"ok\":{},\"passed\":{},\"failed\":{bad},\"tests\":[{}]}}", bad == 0, r.len() - bad, r.iter().map(|t| format!("{{\"name\":{},\"at\":{},\"ok\":{},\"ms\":{:.3},\"output\":{}}}", js(&t.name), js(&t.place), t.ok, t.ms, js(&t.out))).collect::<Vec<_>>().join(",\n")) }
    else { for t in &r { if t.ok { println!("  ok    {} ({:.1} ms)", t.name, t.ms) } else { println!("  FAIL  {} ({})\n{}", t.name, t.place, t.out.trim_end().lines().map(|l| format!("        {l}\n")).collect::<String>()) } } println!("{} passed, {bad} failed", r.len() - bad) }
    if bad > 0 { exit(1) } Ok(())
}
fn inspect(a: &Args) -> Result<(), String> {
    let u = unit(a.pos.first().map(|s| s.as_str()))?; let mut l = u.load(target(a), false, None)?;
    if show(&l, false) { exit(1) }
    if let Some(t) = a.get("layout") {
        let d = ai::find(&l.ck, t).into_iter().find_map(|d| if let vantc::program::Def::Adt(x) = d { Some(x) } else { None }).ok_or(format!("no type named `{t}`"))?;
        if !l.ck.adts[d as usize].params.is_empty() { return Err("generic types have no single layout".into()) }
        let ty = vantc::types::mk(vantc::types::TyK::Adt(d, vec![])); let ly = l.ck.layout(ty);
        println!("{t}: {} bytes, alignment {}", ly.size, ly.align);
        let vs: Vec<(String, Vec<String>)> = match &l.ck.adts[d as usize].kind { vantc::program::AdtKind::Struct(f) => vec![(String::new(), f.iter().map(|f| f.name.clone()).collect())], vantc::program::AdtKind::Enum(v) => v.iter().map(|v| (format!("{}.", v.name), v.fields.iter().enumerate().map(|(i, f)| f.0.clone().unwrap_or(i.to_string())).collect())).collect() };
        for (i, (v, fs)) in vs.iter().enumerate() { for (j, f) in fs.iter().enumerate() { let ft = l.ck.fields(ty, i)[j]; println!("  {:>4}  {v}{f}: {}{}", ly.offs.get(i).and_then(|o| o.get(j)).copied().unwrap_or(0), l.ck.ty_s(ft), if ly.boxed.get(i).and_then(|o| o.get(j)).copied().unwrap_or(false) { " (boxed)" } else { "" }) } }
        return Ok(())
    }
    let p = profile(a, Profile::Release);
    if a.has("ir") { let m = l.lower(Opts { checks: p.checks(), tests: false, wasm: false, memprof: false, separate: false }); print!("{}", vantc::llvm::emit(&m, vantc::llvm::Os::Windows)); return Ok(()) }
    let b = make(a, &u, &mut l, p, How { fresh: true, ..Default::default() })?;
    if a.has("asm") { let s = b.exe.with_file_name(format!("{}.s", u.name)); print!("{}", fs::read_to_string(&s).map_err(|_| "assembly output needs an LLVM profile")?); return Ok(()) }
    let mut v: Vec<(u32, String)> = b.syms.windows(2).map(|w| (w[1].0 - w[0].0, sym_name(&w[0].1, &b.names))).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    println!("{}: {}, {} functions", show_path(&b.exe), kb(b.size), b.syms.len());
    for (n, s) in v.iter().take(25) { println!("{n:>8}  {s}") }
    Ok(())
}
pub fn time(exe: &Path, args: &[String], runs: usize) -> Result<Vec<f64>, String> {
    (0..runs).map(|_| { let t = Instant::now(); let s = Command::new(exe).args(args).stdout(std::process::Stdio::null()).status().map_err(|e| e.to_string())?; if !s.success() { return Err(format!("the program failed with exit code {:?}", s.code())) } Ok(t.elapsed().as_secs_f64() * 1000.0) }).collect()
}
fn stats(v: &[f64]) -> (f64, f64, f64) { let mut v = v.to_vec(); v.sort_by(f64::total_cmp); (v[0], v[v.len() / 2], v[v.len() - 1]) }
fn bench(a: &Args) -> Result<(), String> {
    let u = unit(a.pos.first().map(|s| s.as_str()))?; let mut l = u.load(target(a), false, None)?; if show(&l, false) { exit(1) }
    let b = make(a, &u, &mut l, profile(a, Profile::Release), How::default())?;
    let n = a.get("runs").and_then(|r| r.parse().ok()).unwrap_or(10usize).max(1);
    let (lo, mid, hi) = stats(&time(&abs(&b.exe), &a.rest, n)?);
    if a.has("json") { println!("{{\"runs\":{n},\"min_ms\":{lo:.3},\"median_ms\":{mid:.3},\"max_ms\":{hi:.3},\"bytes\":{}}}", b.size) } else { println!("{n} runs: median {mid:.2} ms (fastest {lo:.2}, slowest {hi:.2}), {}", kb(b.size)) }
    Ok(())
}
fn optimize(a: &Args) -> Result<(), String> {
    let u = unit(a.pos.first().map(|s| s.as_str()))?;
    println!("{:<9} {:>10} {:>10} {:>12}", "profile", "build", "size", "median run");
    for p in [Profile::Dev, Profile::Release, Profile::Speed, Profile::Size] {
        let mut l = u.load(target(a), false, None)?; if show(&l, false) { exit(1) }
        let b = make(a, &u, &mut l, p, How { fresh: true, ..Default::default() })?;
        let (_, m, _) = stats(&time(&abs(&b.exe), &a.rest, 7)?);
        println!("{:<9} {:>7.0} ms {:>10} {m:>9.2} ms", p.name(), b.secs * 1000.0, kb(b.size)); let _ = std::io::stdout().flush();
    }
    Ok(())
}
