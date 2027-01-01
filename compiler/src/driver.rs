//! Loads a program with its imports and runs the front end.
use crate::{ast::Item, diag::*, ir::Module, lower, parser, program::*};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target { Windows, Linux, Wasm }
pub const STD: &[(&str, &str)] = &[
    ("core", include_str!("../../std/core.vant")),
    ("os_windows", include_str!("../../std/os_windows.vant")),
    ("os_wasm", include_str!("../../std/os_wasm.vant")),
    ("os_linux", include_str!("../../std/os_linux.vant")),
    ("os_math", include_str!("../../std/os_math.vant")),
    ("os_math_c", include_str!("../../std/os_math_c.vant")),
    ("fs", include_str!("../../std/fs.vant")),
    ("time", include_str!("../../std/time.vant")),
    ("random", include_str!("../../std/random.vant")),
    ("json", include_str!("../../std/json.vant")),
    ("thread", include_str!("../../std/thread.vant")),
    ("net", include_str!("../../std/net.vant")),
    ("http", include_str!("../../std/http.vant")),
    ("process_linux", include_str!("../../std/process_linux.vant")),
    ("net_linux", include_str!("../../std/net_linux.vant")),
    ("http_send", include_str!("../../std/http_send.vant")),
    ("http_send_linux", include_str!("../../std/http_send_linux.vant")),
    ("process", include_str!("../../std/process.vant")),
    ("regex", include_str!("../../std/regex.vant")),
    ("encode", include_str!("../../std/encode.vant")),
];
/// Is this a module that programs import, rather than a part for one system?
pub fn std_public(n: &str) -> bool { n != "core" && !n.starts_with("os_") && !n.ends_with("_linux") && n != "http_send" }
pub fn std_source(n: &str) -> Option<&'static str> { STD.iter().find(|s| s.0 == n).map(|s| s.1) }

pub struct Loaded { pub ck: Ck, pub user: Vec<u32> }
/// `read` maps a module path such as `geo.shapes` to (file name, text).
pub fn load(main_path: &str, main: String, target: Target, extra: Vec<(String, String, String)>, read: &dyn Fn(&str) -> Option<(String, String)>) -> Loaded {
    let mut src = Sources::default();
    let mut mods: Vec<(String, u32, bool, bool, Vec<Item>)> = vec![];
    let mut diags = vec![];
    let mut add = |src: &mut Sources, name: &str, path: String, text: String, std: bool, pre: bool| -> Vec<String> {
        let text = text.strip_prefix('\u{FEFF}').map(String::from).unwrap_or(text);
        let f = src.add(path, name.into(), text, std);
        let (items, d) = parser::parse(&src.files[f as usize].text, f);
        diags.extend(d);
        let im = items.iter().filter_map(|i| if let Item::Import(i) = i { Some(i.path.join(".")) } else { None }).collect();
        mods.push((name.into(), f, std, pre, items));
        im
    };
    let os = match target { Target::Windows => "os_windows", Target::Linux => "os_linux", Target::Wasm => "os_wasm" };
    for n in ["core", os, if target == Target::Linux { "os_math" } else { "os_math_c" }] { add(&mut src, n, format!("std/{n}.vant"), std_source(n).unwrap_or("").into(), true, true); }
    let mut todo = add(&mut src, "main", main_path.into(), main, false, false);
    let mut seen: HashSet<String> = extra.iter().map(|e| e.0.clone()).collect();
    for (m, p, t) in extra { todo.extend(add(&mut src, &m, p, t, false, false)) }
    while let Some(m) = todo.pop() {
        if !seen.insert(m.clone()) { continue }
        if let Some(s) = m.strip_prefix("std.") { let own = if target == Target::Linux { std_source(&format!("{s}_linux")) } else { None }; if let Some(t) = own.or_else(|| std_source(s)) { todo.extend(add(&mut src, &m, format!("std/{s}{}.vant", if own.is_some() { "_linux" } else { "" }), t.into(), true, false)) } continue }
        if let Some((p, t)) = read(&m) { todo.extend(add(&mut src, &m, p, t, false, false)) }
    }
    let mut ck = Ck::new(src);
    crate::layout::reset(if target == Target::Wasm { 4 } else { 8 });
    ck.diags = diags;
    let v: Vec<(u32, bool, Vec<Item>)> = mods.into_iter().map(|(n, f, s, p, i)| (ck.add_module(&n, f, s), p, i)).collect();
    ck.collect(v);
    let user = (0..ck.mods.len() as u32).filter(|m| !ck.mods[*m as usize].is_std).collect();
    Loaded { ck, user }
}
impl Loaded {
    pub fn failed(&self) -> bool { self.ck.diags.iter().any(|d| !d.warning) }
    /// Check every function that can be checked without a caller.
    pub fn check_all(&mut self) {
        for f in 0..self.ck.fns.len() as u32 {
            let i = &self.ck.fns[f as usize];
            if i.ext.is_some() || i.decl.body.is_none() || self.ck.mods[i.module as usize].is_std { continue }
            if i.tparams.is_empty() && !i.sig.params.iter().any(|p| matches!(&*p.1.k(), crate::types::TyK::Fn { .. })) { let n = self.ck.inst(f, Default::default(), vec![]); self.ck.body(n); }
        }
        for c in 0..self.ck.consts.len() as u32 { if !self.ck.mods[self.ck.consts[c as usize].module as usize].is_std { let s = self.ck.consts[c as usize].decl.name_span; self.ck.cx.unsafe_ = 1; self.ck.const_(c, s); self.ck.cx.unsafe_ = 0; } }
        // Bodies reached through generic calls.
        let mut i = 0;
        while i < self.ck.insts.len() { let f = self.ck.insts[i].f; if !self.ck.mods[self.ck.fns[f as usize].module as usize].is_std && self.ck.fns[f as usize].ext.is_none() { self.ck.body(i as u32); } i += 1 }
        // After a syntax error, names may be missing only because their line was skipped.
        if self.ck.diags.iter().any(|d| d.code.starts_with("E01")) { self.ck.diags.retain(|d| d.code.starts_with("E01")) }
        self.lint();
        let src = &self.ck.src;
        self.ck.diags.sort_by_key(|d| (d.span.file, d.span.start, src.files.len()));
    }
    fn lint(&mut self) {
        let ck = &mut self.ck;
        for m in 0..ck.mods.len() {
            if ck.mods[m].is_std { continue }
            for (n, s) in ck.mods[m].imports.clone() { if !ck.mods[m].used.borrow().contains(&n) { let mut d = Diag::new("W0501", s, format!("`{n}` is imported but not used")); d.warning = true; ck.diags.push(d) } }
        }
        for f in 0..ck.fns.len() { let i = &ck.fns[f]; if ck.mods[i.module as usize].is_std || i.decl.body.is_none() || i.ext.is_some() { continue } if !ck.insts.iter().any(|x| x.f == f as u32) { let mut d = Diag::new("W0502", i.decl.name_span, format!("generic function `{}` is never called, so its body was not checked", i.decl.name)); d.warning = true; ck.diags.push(d) } }
    }
    pub fn main_fn(&self) -> Option<u32> { self.ck.mods.iter().find(|m| m.name == "main").and_then(|m| m.defs.get("main")).and_then(|d| if let Def::Fn(f) = d { Some(*f) } else { None }) }
    pub fn tests(&self) -> Vec<u32> { (0..self.ck.fns.len() as u32).filter(|f| self.ck.fns[*f as usize].test).collect() }
    pub fn exports(&self) -> Vec<u32> { (0..self.ck.fns.len() as u32).filter(|f| self.ck.fns[*f as usize].decl.export).collect() }
    pub fn lower(&mut self, opts: lower::Opts) -> Module {
        let (m, t, e) = (if opts.tests { None } else { self.main_fn() }, if opts.tests { self.tests() } else { vec![] }, self.exports());
        lower::lower(&mut self.ck, m, t, e, opts)
    }
}
