//! Turns IR into an executable with LLVM and the built-in linker.
use crate::{driver::Target, ir::Module, link, llvm};
use std::{collections::HashMap, path::{Path, PathBuf}, process::Command, time::Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Profile { Dev, Release, Speed, Size, Memory }
impl Profile {
    pub fn parse(s: &str) -> Option<Profile> { Some(match s { "dev" | "debug" => Profile::Dev, "release" | "balanced" => Profile::Release, "speed" => Profile::Speed, "size" => Profile::Size, "memory" => Profile::Memory, _ => return None }) }
    pub fn name(self) -> &'static str { match self { Profile::Dev => "dev", Profile::Release => "release", Profile::Speed => "speed", Profile::Size => "size", Profile::Memory => "memory" } }
    pub fn checks(self) -> bool { self == Profile::Dev }
}
/// The folder with `opt` and `llc`.
pub fn llvm_dir() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "llc.exe" } else { "llc" };
    let ok = |p: PathBuf| p.join(exe).is_file().then_some(p);
    if let Some(p) = std::env::var_os("VANT_LLVM") { if let Some(p) = ok(p.into()) { return Some(p) } }
    if let Ok(e) = std::env::current_exe() { if let Some(p) = e.parent().and_then(|d| ok(d.join("llvm"))) { return Some(p) } }
    let cache = std::env::temp_dir().join("vant-llvm-path");
    if cfg!(windows) { if let Ok(s) = std::fs::read_to_string(&cache) { if let Some(p) = ok(s.trim().into()) { return Some(p) } } }
    if let Some(p) = std::env::var_os("PATH").and_then(|v| std::env::split_paths(&v).find_map(|d| ok(d))) { return Some(p) }
    let out = Command::new("rustc").arg("--print").arg("sysroot").output().ok()?;
    let root = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
    for d in std::fs::read_dir(root.join("lib/rustlib")).ok()?.flatten() { if let Some(p) = ok(d.path().join("bin")) { let _ = std::fs::write(&cache, p.to_string_lossy().as_bytes()); return Some(p) } }
    None
}
fn tool(name: &str, args: &[&str]) -> Result<(), String> {
    let dir = llvm_dir().ok_or("LLVM was not found. Optimized builds need `opt` and `llc`: run `rustup component add llvm-tools`, or set VANT_LLVM to a folder that contains them")?;
    let o = Command::new(dir.join(name)).args(args).output().map_err(|e| format!("cannot start {name}: {e}"))?;
    if !o.status.success() { return Err(format!("{name} failed (this is a compiler bug):\n{}", String::from_utf8_lossy(&o.stderr).lines().take(12).collect::<Vec<_>>().join("\n"))) }
    Ok(())
}
pub struct Times { pub opt: f64, pub llc: f64, pub link: f64 }
pub struct Out { pub exe: Vec<u8>, pub syms: link::Symbols, pub times: Times }
pub fn libs(m: &Module) -> HashMap<String, String> { m.exts.iter().filter(|e| !e.lib.is_empty()).map(|e| (e.name.clone(), e.lib.clone())).collect() }

pub fn llvm(m: &Module, target: Target, p: Profile, native: bool, dir: &Path, stem: &str, gui: bool, asm: bool) -> Result<Out, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let os = if target == Target::Linux { llvm::Os::Linux } else { llvm::Os::Windows };
    let (ll, bc, ob) = (dir.join(format!("{stem}.ll")), dir.join(format!("{stem}.bc")), dir.join(format!("{stem}.obj")));
    let s = |p: &PathBuf| p.to_string_lossy().into_owned();
    std::fs::write(&ll, llvm::emit(m, os)).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let lvl = match p { Profile::Dev => "-O1", Profile::Size | Profile::Memory => "-O2", _ => "-O3" };
    let cpu = if native { "-mcpu=native" } else { "-mcpu=x86-64-v2" };
    tool("opt", &[lvl, cpu, &s(&ll), "-o", &s(&bc)])?;
    let t1 = Instant::now();
    let l2 = match p { Profile::Dev => "-O1", Profile::Size | Profile::Memory => "-O2", _ => "-O3" };
    let mut a = vec![l2, cpu, "-filetype=obj", "-function-sections=0", "-data-sections=0"];
    if target == Target::Linux { a.push("-relocation-model=static") }
    let (b, o) = (s(&bc), s(&ob)); a.extend([b.as_str(), "-o", o.as_str()]);
    tool("llc", &a)?;
    if asm { let f = s(&dir.join(format!("{stem}.s"))); tool("llc", &[l2, cpu, "--x86-asm-syntax=intel", &b, "-o", &f])?; }
    let t2 = Instant::now();
    let obj = std::fs::read(&ob).map_err(|e| e.to_string())?;
    let (exe, syms) = if target == Target::Linux { link::elf(&obj, "_start")? } else { link::pe(&obj, "_start", &libs(m), gui)? };
    if std::env::var_os("VANT_KEEP").is_none() { for f in [&ll, &bc, &ob] { let _ = std::fs::remove_file(f); } }
    Ok(Out { exe, syms, times: Times { opt: (t1 - t0).as_secs_f64(), llc: (t2 - t1).as_secs_f64(), link: t2.elapsed().as_secs_f64() } })
}
