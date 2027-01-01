//! A small linker. It reads one object file and writes a complete executable,
//! so building a program needs no external linker, SDK or C runtime.
use object::{coff::CoffFile, elf, pe, read::{Object, ObjectSection, ObjectSymbol, RelocationFlags, RelocationTarget, SymbolSection}};
use std::collections::{BTreeMap, HashMap};

const CHKSTK: &[u8] = &[0x51, 0x50, 0x48, 0x3D, 0, 0x10, 0, 0, 0x48, 0x8D, 0x4C, 0x24, 0x18, 0x72, 0x19, 0x48, 0x81, 0xE9, 0, 0x10, 0, 0, 0x48, 0x83, 0x09, 0, 0x48, 0x2D, 0, 0x10, 0, 0, 0x48, 0x3D, 0, 0x10, 0, 0, 0x77, 0xE7, 0x48, 0x29, 0xC1, 0x48, 0x83, 0x09, 0, 0x58, 0x59, 0xC3];
fn up(n: usize, a: usize) -> usize { n.div_ceil(a) * a }
fn pad(v: &mut Vec<u8>, a: usize) { let n = up(v.len(), a); v.resize(n, 0xCC) }
fn p32(v: &mut [u8], at: usize, x: u32) { v[at..at + 4].copy_from_slice(&x.to_le_bytes()) }

/// Where the code of a function starts, for profilers.
pub type Symbols = Vec<(u32, String)>;

/// Link a COFF object into a PE32+ executable. `libs` maps an imported name to its DLL.
pub fn pe(obj: &[u8], entry: &str, libs: &HashMap<String, String>, gui: bool) -> Result<(Vec<u8>, Symbols), String> {
    let f: CoffFile = CoffFile::parse(obj).map_err(|e| format!("cannot read the object file: {e}"))?;
    // Group input sections by purpose: code, read-only, writable, zeroed.
    let (mut text, mut ro, mut data) = (Vec::new(), vec![0u8; 0], Vec::new());
    let mut place: HashMap<usize, (u8, usize)> = HashMap::new();
    let mut bss = 0usize;
    for s in f.sections() {
        let n = s.name().unwrap_or("");
        let fl = match s.flags() { object::SectionFlags::Coff { characteristics } => characteristics.0, _ => 0 };
        let a = s.align().max(1) as usize;
        if fl & pe::IMAGE_SCN_LNK_REMOVE.0 != 0 || n.starts_with(".debug") || n.starts_with(".pdata") || n.starts_with(".xdata") || s.size() == 0 { continue }
        let d = s.data().map_err(|e| e.to_string())?;
        if fl & pe::IMAGE_SCN_CNT_UNINITIALIZED_DATA.0 != 0 { bss = up(bss, a); place.insert(s.index().0, (3, bss)); bss += s.size() as usize; continue }
        let (k, v) = if fl & pe::IMAGE_SCN_MEM_EXECUTE.0 != 0 { (0, &mut text) } else if fl & pe::IMAGE_SCN_MEM_WRITE.0 != 0 { (2, &mut data) } else { (1, &mut ro) };
        pad(v, a); place.insert(s.index().0, (k, v.len())); v.extend_from_slice(d);
    }
    // Resolve undefined symbols to DLL imports.
    let mut imports: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut need: Vec<(String, bool)> = vec![];
    let mut referenced: HashMap<usize, ()> = HashMap::new();
    for s in f.sections() { for (_, r) in s.relocations() { if let RelocationTarget::Symbol(i) = r.target() { referenced.insert(i.0, ()); } } }
    for s in f.symbols().filter(|s| s.is_undefined() && referenced.contains_key(&s.index().0)) {
        let n = s.name().unwrap_or("");
        if n == "___chkstk_ms" || n == "__chkstk" || n == "_fltused" { continue }
        let (base, direct) = match n.strip_prefix("__imp_") { Some(b) => (b, true), None => (n, false) };
        let lib = libs.get(base).cloned().or_else(|| matches!(base, "memcpy" | "memset" | "memmove" | "memcmp").then(|| "ntdll.dll".into())).or_else(|| matches!(base, "fma" | "fmaf" | "sin" | "cos" | "exp" | "log" | "pow" | "fmod" | "floor" | "ceil" | "trunc" | "round" | "floorf" | "ceilf" | "truncf").then(|| "ucrtbase.dll".into())).ok_or_else(|| format!("undefined symbol `{base}`"))?;
        let v = imports.entry(lib).or_default();
        if !v.iter().any(|x| x == base) { v.push(base.into()) }
        need.push((base.into(), direct));
    }
    pad(&mut text, 16);
    let chk = text.len(); if f.symbols().any(|s| s.is_undefined() && s.name().is_ok_and(|n| n.contains("chkstk"))) { text.extend_from_slice(CHKSTK); pad(&mut text, 16) }
    let mut thunks: HashMap<String, usize> = HashMap::new();
    for (n, direct) in &need { if !direct && !thunks.contains_key(n) { thunks.insert(n.clone(), text.len()); text.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0, 0xCC, 0xCC]) } }
    // Import tables live at the end of the read-only section.
    while ro.len() % 16 != 0 { ro.push(0) }
    let hdr = 0x400usize;
    let text_rva = 0x1000usize;
    let ro_rva = text_rva + up(text.len().max(1), 0x1000);
    let nlib = imports.len();
    let desc = ro.len(); ro.resize(desc + 20 * (nlib + 1), 0);
    let mut iat_of: HashMap<String, usize> = HashMap::new();
    let iat_start = ro.len();
    let count: usize = imports.values().map(|v| v.len() + 1).sum();
    ro.resize(iat_start + count * 8, 0);
    let ilt_start = ro.len(); ro.resize(ilt_start + count * 8, 0);
    let mut k = 0;
    for (i, (lib, names)) in imports.iter().enumerate() {
        let first = k;
        for n in names {
            if ro.len() % 2 == 1 { ro.push(0) }
            let h = ro.len(); ro.extend_from_slice(&[0, 0]); ro.extend_from_slice(n.as_bytes()); ro.push(0);
            let rva = (ro_rva + h) as u32;
            p32(&mut ro, iat_start + k * 8, rva); p32(&mut ro, ilt_start + k * 8, rva);
            iat_of.insert(n.clone(), ro_rva + iat_start + k * 8);
            k += 1;
        }
        k += 1;
        let nm = ro.len(); ro.extend_from_slice(lib.as_bytes()); ro.push(0);
        let d = desc + i * 20;
        p32(&mut ro, d, (ro_rva + ilt_start + first * 8) as u32); p32(&mut ro, d + 12, (ro_rva + nm) as u32); p32(&mut ro, d + 16, (ro_rva + iat_start + first * 8) as u32);
    }
    let data_rva = ro_rva + up(ro.len().max(1), 0x1000);
    while data.len() % 16 != 0 { data.push(0) }
    let bss_rva = data_rva + data.len();
    let data_v = data.len() + bss;
    let reloc_rva = data_rva + up(data_v.max(1), 0x1000);
    for (n, t) in &thunks { let at = text_rva + t; p32(&mut text, t + 2, (iat_of[n] as i64 - (at as i64 + 6)) as u32) }
    let base = [text_rva, ro_rva, data_rva, bss_rva];
    const IMAGE: u64 = 0x1_4000_0000;
    let mut abs: Vec<u32> = vec![];
    let sym_rva = |i: object::SymbolIndex| -> Result<Option<usize>, String> {
        let s = f.symbol_by_index(i).map_err(|e| e.to_string())?;
        Ok(match s.section() {
            SymbolSection::Section(x) => place.get(&x.0).map(|(k, o)| base[*k as usize] + o + s.address() as usize),
            SymbolSection::Undefined => { let n = s.name().unwrap_or(""); if n.contains("chkstk") { Some(text_rva + chk) } else if n == "_fltused" { Some(0) } else if let Some(b) = n.strip_prefix("__imp_") { iat_of.get(b).copied() } else { thunks.get(n).map(|t| text_rva + t) } }
            SymbolSection::Absolute => Some(s.address() as usize),
            _ => None,
        })
    };
    for s in f.sections() {
        let Some(&(k, o)) = place.get(&s.index().0) else { continue };
        for (off, r) in s.relocations() {
            let RelocationTarget::Symbol(si) = r.target() else { continue };
            let RelocationFlags::Coff { typ } = r.flags() else { continue };
            let Some(target) = sym_rva(si)? else { return Err("a relocation points into a discarded section".into()) };
            let buf = match k { 0 => &mut text, 1 => &mut ro, 2 => &mut data, _ => continue };
            let at = o + off as usize;
            let rva = base[k as usize] + at;
            let cur = i32::from_le_bytes(buf[at..at + 4].try_into().unwrap()) as i64;
            match typ.0 {
                1 => { let cur = i64::from_le_bytes(buf[at..at + 8].try_into().unwrap()); buf[at..at + 8].copy_from_slice(&((IMAGE as i64 + target as i64 + cur) as u64).to_le_bytes()); abs.push(rva as u32) }
                3 => p32(buf, at, (target as i64 + cur) as u32),
                4..=9 => p32(buf, at, (target as i64 + cur - (rva as i64 + 4 + (typ.0 as i64 - 4))) as u32),
                t => return Err(format!("unsupported relocation type {t}")),
            }
        }
    }
    // Base relocations allow address randomization.
    let mut reloc: Vec<u8> = vec![];
    abs.sort();
    let mut i = 0;
    while i < abs.len() {
        let page = abs[i] & !0xFFF; let st = reloc.len(); reloc.extend_from_slice(&page.to_le_bytes()); reloc.extend_from_slice(&[0; 4]);
        while i < abs.len() && abs[i] & !0xFFF == page { reloc.extend_from_slice(&(0xA000u16 | (abs[i] & 0xFFF) as u16).to_le_bytes()); i += 1 }
        if reloc.len() % 4 != 0 { reloc.extend_from_slice(&[0, 0]) }
        let n = (reloc.len() - st) as u32; p32(&mut reloc, st + 4, n);
    }
    let mut entry_rva = None; let mut syms = vec![];
    for s in f.symbols() { if s.is_definition() { let n = s.name().unwrap_or(""); if let Some(r) = sym_rva(s.index())? { if n == entry { entry_rva = Some(r) } if r >= text_rva && r < ro_rva && !n.starts_with('.') { syms.push(((r - text_rva) as u32, n.to_string())) } } } }
    syms.sort();
    let entry_rva = entry_rva.ok_or("no entry point")?;
    // Headers.
    let mut secs: Vec<(&[u8; 8], usize, usize, &[u8], u32)> = vec![(b".text\0\0\0", text_rva, text.len(), &text, 0x6000_0020), (b".rdata\0\0", ro_rva, ro.len(), &ro, 0x4000_0040)];
    if data_v > 0 { secs.push((b".data\0\0\0", data_rva, data_v, &data, 0xC000_0040)) }
    if !reloc.is_empty() { secs.push((b".reloc\0\0", reloc_rva, reloc.len(), &reloc, 0x4200_0040)) }
    let image = secs.iter().map(|s| up(s.1 + s.2, 0x1000)).max().unwrap();
    let mut o = vec![0u8; hdr];
    o[0] = b'M'; o[1] = b'Z'; p32(&mut o, 0x3C, 0x40);
    o[0x40..0x44].copy_from_slice(b"PE\0\0");
    let w16 = |o: &mut Vec<u8>, at: usize, v: u16| o[at..at + 2].copy_from_slice(&v.to_le_bytes());
    w16(&mut o, 0x44, 0x8664); w16(&mut o, 0x46, secs.len() as u16); w16(&mut o, 0x54, 240); w16(&mut o, 0x56, if reloc.is_empty() { 0x23 } else { 0x22 });
    let h = 0x58;
    w16(&mut o, h, 0x20B); o[h + 2] = 14;
    p32(&mut o, h + 4, up(text.len(), 512) as u32); p32(&mut o, h + 8, up(ro.len() + data.len(), 512) as u32);
    p32(&mut o, h + 16, entry_rva as u32); p32(&mut o, h + 20, text_rva as u32);
    o[h + 24..h + 32].copy_from_slice(&IMAGE.to_le_bytes());
    p32(&mut o, h + 32, 0x1000); p32(&mut o, h + 36, 512);
    w16(&mut o, h + 40, 6); w16(&mut o, h + 48, 6);
    p32(&mut o, h + 56, image as u32); p32(&mut o, h + 60, hdr as u32);
    w16(&mut o, h + 68, if gui { 2 } else { 3 }); w16(&mut o, h + 70, if reloc.is_empty() { 0x8100 } else { 0x8160 });
    o[h + 72..h + 80].copy_from_slice(&(8u64 << 20).to_le_bytes()); o[h + 80..h + 88].copy_from_slice(&0x4000u64.to_le_bytes());
    o[h + 88..h + 96].copy_from_slice(&(1u64 << 20).to_le_bytes()); o[h + 96..h + 104].copy_from_slice(&0x1000u64.to_le_bytes());
    p32(&mut o, h + 108, 16);
    let dir = |o: &mut Vec<u8>, i: usize, rva: usize, n: usize| { p32(o, h + 112 + i * 8, rva as u32); p32(o, h + 116 + i * 8, n as u32) };
    dir(&mut o, 1, ro_rva + desc, 20 * (nlib + 1));
    dir(&mut o, 12, ro_rva + iat_start, count * 8);
    if !reloc.is_empty() { dir(&mut o, 5, reloc_rva, reloc.len()) }
    let mut file = hdr;
    for (i, (n, rva, vs, d, fl)) in secs.iter().enumerate() {
        let at = h + 240 + i * 40;
        o[at..at + 8].copy_from_slice(*n);
        let raw = up(d.len(), 512);
        p32(&mut o, at + 8, *vs as u32); p32(&mut o, at + 12, *rva as u32); p32(&mut o, at + 16, raw as u32); p32(&mut o, at + 20, if raw > 0 { file as u32 } else { 0 }); p32(&mut o, at + 36, *fl);
        file += raw;
    }
    for (_, _, _, d, _) in &secs { o.extend_from_slice(d); let n = up(o.len(), 512); o.resize(n, 0) }
    Ok((o, syms))
}

/// The entry point, threads and memory copies for Linux; see linux/start.s.
const START: &[u8] = include_bytes!("linux/start.bin");
const NAMES: &[(&str, usize)] = &[("vant_thread", 16), ("vant_local", 80), ("memcpy", 96), ("memmove", 96), ("memset", 384), ("memcmp", 512), ("bcmp", 512), ("vant_syscall", 576)];

/// Link an ELF object into a static Linux executable.
pub fn elf(obj: &[u8], entry: &str) -> Result<(Vec<u8>, Symbols), String> {
    let f = object::File::parse(obj).map_err(|e| format!("cannot read the object file: {e}"))?;
    const IMAGE: usize = 0x400000;
    let (mut text, mut ro, mut data) = (START.to_vec(), vec![], vec![]);
    let mut place: HashMap<usize, (u8, usize)> = HashMap::new();
    let mut bss = 0;
    for s in f.sections() {
        let object::SectionFlags::Elf { sh_flags, .. } = s.flags() else { continue };
        let fl = sh_flags.0 as u64;
        if fl & elf::SHF_ALLOC.0 as u64 == 0 || s.size() == 0 || s.name().is_ok_and(|n| n.starts_with(".eh_frame")) { continue }
        let a = s.align().max(1) as usize;
        if s.kind().is_bss() { bss = up(bss, a); place.insert(s.index().0, (3, bss)); bss += s.size() as usize; continue }
        let (k, v) = if fl & elf::SHF_EXECINSTR.0 as u64 != 0 { (0, &mut text) } else if fl & elf::SHF_WRITE.0 as u64 != 0 { (2, &mut data) } else { (1, &mut ro) };
        pad(v, a); place.insert(s.index().0, (k, v.len())); v.extend_from_slice(s.data().map_err(|e| e.to_string())?);
    }
    while data.len() % 64 != 0 { data.push(0) }
    let hdr = 64 + 56 * 4;
    let t_off = up(hdr, 64); let t_va = IMAGE + t_off;
    let r_off = up(t_off + text.len(), 4096); let r_va = IMAGE + r_off;
    let d_off = up(r_off + ro.len(), 4096); let d_va = IMAGE + d_off;
    let base = [t_va, r_va, d_va, d_va + data.len()];
    let va = |i: object::SymbolIndex| -> Result<usize, String> { let s = f.symbol_by_index(i).map_err(|e| e.to_string())?; match s.section() { SymbolSection::Section(x) => place.get(&x.0).map(|(k, o)| base[*k as usize] + o + s.address() as usize).ok_or_else(|| "relocation into a discarded section".into()), _ => { let n = s.name().unwrap_or("?"); NAMES.iter().find(|x| x.0 == n).map(|x| t_va + x.1).ok_or_else(|| format!("`{n}` is not available for Linux")) } } };
    for s in f.sections() {
        let Some(&(k, o)) = place.get(&s.index().0) else { continue };
        for (off, r) in s.relocations() {
            let RelocationTarget::Symbol(si) = r.target() else { continue };
            let RelocationFlags::Elf { r_type } = r.flags() else { continue };
            let t = va(si)? as i64 + r.addend();
            let at = o + off as usize; let pc = (base[k as usize] + at) as i64;
            let buf = match k { 0 => &mut text, 1 => &mut ro, 2 => &mut data, _ => continue };
            match r_type.0 { 1 => buf[at..at + 8].copy_from_slice(&t.to_le_bytes()), 2 | 4 => p32(buf, at, (t - pc) as u32), 10 | 11 => p32(buf, at, t as u32), x => return Err(format!("unsupported relocation type {x}")) }
        }
    }
    let mut e = None; let mut syms = vec![];
    for s in f.symbols() { if s.is_definition() { let n = s.name().unwrap_or(""); if let Ok(v) = va(s.index()) { if n == entry { e = Some(v) } if v >= t_va && v < t_va + text.len() && !n.is_empty() { syms.push(((v - t_va) as u32, n.to_string())) } } } }
    syms.sort();
    let e = e.ok_or("no entry point")?;
    // The first bytes of the program call the entry function with a tidy stack.
    p32(&mut text, 3, (e as i64 - (t_va + 7) as i64) as u32);
    let e = t_va;
    let mut o = vec![0u8; hdr];
    o[..16].copy_from_slice(&[0x7F, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let w = |o: &mut Vec<u8>, at: usize, v: u64, n: usize| o[at..at + n].copy_from_slice(&v.to_le_bytes()[..n]);
    w(&mut o, 16, 2, 2); w(&mut o, 18, 62, 2); w(&mut o, 20, 1, 4); w(&mut o, 24, e as u64, 8); w(&mut o, 32, 64, 8); w(&mut o, 52, 64, 2); w(&mut o, 54, 56, 2); w(&mut o, 56, 4, 2);
    let segs = [(1u64, 5u64, 0usize, IMAGE, t_off + text.len(), t_off + text.len()), (1, 4, r_off, r_va, ro.len(), ro.len()), (1, 6, d_off, d_va, data.len(), data.len() + bss), (0x6474e551, 6, 0, 0, 0, 0)];
    for (i, (ty, fl, off, v, fs, ms)) in segs.iter().enumerate() { let a = 64 + i * 56; let ty = if *ty == 1 && *ms == 0 { 0 } else { *ty }; w(&mut o, a, ty, 4); w(&mut o, a + 4, *fl, 4); w(&mut o, a + 8, *off as u64, 8); w(&mut o, a + 16, *v as u64, 8); w(&mut o, a + 24, *v as u64, 8); w(&mut o, a + 32, *fs as u64, 8); w(&mut o, a + 40, *ms as u64, 8); w(&mut o, a + 48, 4096, 8); }
    o.resize(t_off, 0); o.extend_from_slice(&text); o.resize(r_off, 0); o.extend_from_slice(&ro); o.resize(d_off, 0); o.extend_from_slice(&data);
    Ok((o, syms))
}
