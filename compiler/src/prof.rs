//! A sampling profiler: it looks at where the main thread is about 1,000 times per second.
use crate::sym_name;
use std::{collections::HashMap, ffi::c_void, os::windows::io::AsRawHandle, path::Path, process::Command, time::{Duration, Instant}};
type H = *mut c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(f: u32, pid: u32) -> H; fn Thread32First(s: H, e: *mut Te) -> i32; fn Thread32Next(s: H, e: *mut Te) -> i32;
    fn OpenThread(a: u32, i: i32, id: u32) -> H; fn SuspendThread(t: H) -> u32; fn ResumeThread(t: H) -> u32; fn GetThreadContext(t: H, c: *mut Cx) -> i32; fn CloseHandle(h: H) -> i32;
    fn K32EnumProcessModules(p: H, m: *mut H, cb: u32, need: *mut u32) -> i32;
}
#[repr(C)] struct Te { size: u32, use_: u32, tid: u32, pid: u32, pri: i32, delta: i32, flags: u32 }
#[repr(C, align(16))] struct Cx([u8; 1232]);
pub fn run(exe: &Path, args: &[String], syms: &[(u32, String)], names: &[String], json: bool) -> Result<(), String> {
    let mut c = Command::new(exe).args(args).spawn().map_err(|e| e.to_string())?;
    let (pid, ph) = (c.id(), c.as_raw_handle() as H);
    let (mut n, mut hits, mut base): (usize, HashMap<String, usize>, u64) = (0, HashMap::new(), 0);
    let t0 = Instant::now();
    // SAFETY: plain Windows calls on a child process that we own; buffers have the documented sizes.
    unsafe {
        let s = CreateToolhelp32Snapshot(4, 0); let mut e = Te { size: 28, use_: 0, tid: 0, pid: 0, pri: 0, delta: 0, flags: 0 }; let mut tid = 0;
        let mut ok = Thread32First(s, &mut e); while ok != 0 { if e.pid == pid { tid = e.tid; break } ok = Thread32Next(s, &mut e) } CloseHandle(s);
        let t = OpenThread(0x1A, 0, tid);
        while c.try_wait().map_err(|e| e.to_string())?.is_none() {
            if base == 0 { let mut m: H = std::ptr::null_mut(); let mut need = 0; if K32EnumProcessModules(ph, &mut m, 8, &mut need) != 0 { base = m as u64 } }
            if !t.is_null() && base != 0 && SuspendThread(t) != u32::MAX {
                let mut x = Cx([0; 1232]); x.0[48..52].copy_from_slice(&0x100001u32.to_le_bytes());
                if GetThreadContext(t, &mut x) != 0 {
                    let ip = u64::from_le_bytes(x.0[248..256].try_into().unwrap()); let rva = ip.wrapping_sub(base + 0x1000); n += 1;
                    let end = syms.last().map_or(0, |s| s.0 as u64 + 4096);
                    let f = if rva < end { let i = syms.partition_point(|s| s.0 as u64 <= rva); if i > 0 { sym_name(&syms[i - 1].1, names) } else { "?".into() } } else { "(operating system)".into() };
                    *hits.entry(f).or_default() += 1;
                }
                ResumeThread(t);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if !t.is_null() { CloseHandle(t); }
    }
    let mut v: Vec<_> = hits.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if json { println!("[{}]", v.iter().map(|(f, k)| format!("{{\"function\":{},\"percent\":{:.1}}}", vantc::diag::js(f), *k as f64 * 100.0 / n as f64)).collect::<Vec<_>>().join(",")); return Ok(()) }
    eprintln!("\n{:.0} ms, {n} samples. Library functions may be merged into their caller and then count as the caller.", t0.elapsed().as_secs_f64() * 1000.0);
    for (f, k) in v.iter().take(15) { eprintln!("{:>6.1}%  {f}", *k as f64 * 100.0 / n as f64) }
    Ok(())
}
