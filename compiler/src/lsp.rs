//! Language server: diagnostics, hover, go to definition, completion, formatting and quick fixes.
use crate::unit;
use std::{collections::HashMap, io::{BufRead, Read, Write}, path::{Path, PathBuf}};
use vantc::{ai, diag::{Span, js}, driver::{Loaded, Target}, fmt, json::J, lexer::KEYWORDS, program::{AdtKind, Def}, project::show_path};

struct Srv { open: HashMap<String, String>, last: HashMap<String, Loaded> }
fn path(uri: &str) -> String {
    let p = uri.strip_prefix("file:///").map(|p| if cfg!(windows) { p.to_string() } else { format!("/{p}") }).unwrap_or(uri.into());
    let b = p.as_bytes(); let mut o = vec![]; let mut i = 0;
    while i < b.len() { if b[i] == b'%' { if let Some(x) = p.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { o.push(x); i += 3; continue } } o.push(b[i]); i += 1 }
    String::from_utf8_lossy(&o).into()
}
fn uri(p: &str) -> String { let f = std::fs::canonicalize(p).unwrap_or(PathBuf::from(p)); let s = f.to_string_lossy().replace('\\', "/"); let s = s.strip_prefix("//?/").unwrap_or(&s).to_string(); let mut o = String::from("file://"); if !s.starts_with('/') { o.push('/') } for c in s.chars() { if c.is_ascii_alphanumeric() || "/-_.~".contains(c) { o.push(c) } else { for b in c.to_string().bytes() { o += &format!("%{b:02X}") } } } o }
/// Editors count UTF-16 units; the compiler counts bytes.
fn pos(l: &Loaded, f: u32, off: u32) -> String { let (ln, _) = l.ck.src.pos(f, off); let s = &l.ck.src.files[f as usize]; let st = s.lines[ln - 1] as usize; format!("{{\"line\":{},\"character\":{}}}", ln - 1, s.text[st..off as usize].encode_utf16().count()) }
fn range(l: &Loaded, s: Span) -> String { format!("{{\"start\":{},\"end\":{}}}", pos(l, s.file, s.start), pos(l, s.file, s.end)) }
fn offset(text: &str, p: &J) -> u32 { let (ln, ch) = (p.get("line").num(), p.get("character").num()); let st: usize = text.split_inclusive('\n').take(ln).map(str::len).sum(); let mut n = 0; for (i, c) in text[st..].char_indices() { if n >= ch || c == '\n' { return (st + i) as u32 } n += c.len_utf16() } text.len() as u32 }

impl Srv {
    fn send(&self, s: &str) { let mut o = std::io::stdout().lock(); let _ = write!(o, "Content-Length: {}\r\n\r\n{s}", s.len()); let _ = o.flush(); }
    fn check(&mut self, p: &str) {
        let Ok(u) = unit(Some(p)) else { return };
        // Check the whole project when the file belongs to one.
        let u = match &u.proj { Some(x) => unit(Some(&x.root.to_string_lossy())).unwrap_or(u), None => u };
        let open = self.open.clone();
        let Ok(l) = u.load(if cfg!(windows) { Target::Windows } else { Target::Linux }, true, Some(&|f| open.iter().find(|o| show_path(Path::new(o.0)) == f).map(|o| o.1.clone()))) else { return };
        for (i, f) in l.ck.src.files.iter().enumerate().filter(|f| !f.1.is_std) {
            let d: Vec<String> = l.ck.diags.iter().filter(|d| d.span.file == i as u32).map(|d| { let mut m = d.msg.clone(); if let (Some(a), Some(b)) = (&d.expected, &d.found) { m += &format!("\nexpected {a}\nfound {b}") } for n in &d.notes { m += &format!("\n{}", n.1) } format!("{{\"range\":{},\"severity\":{},\"code\":{},\"source\":\"vant\",\"message\":{}}}", range(&l, d.span), if d.warning { 2 } else { 1 }, js(d.code), js(&m)) }).collect();
            self.send(&format!("{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":{},\"diagnostics\":[{}]}}}}", js(&uri(&f.path)), d.join(",")));
        }
        self.last.insert(p.into(), l);
    }
    fn answer(&mut self, m: &str, p: &J) -> String {
        let f = path(p.get("textDocument").get("uri").str());
        let text = self.open.get(&f).cloned().unwrap_or_default();
        let off = offset(&text, p.get("position"));
        let Some(l) = self.last.get(&f) else { return "null".into() };
        let ck = &l.ck; let name = show_path(Path::new(&f));
        let Some(file) = ck.src.files.iter().position(|x| x.path == name).map(|x| x as u32) else { return "null".into() };
        match m {
            "textDocument/hover" => {
                let (t, d) = ai::at(ck, file, off);
                let s = match (d, t) { (Some((_, d)), _) => { let doc = ai::doc(ck, d); format!("```vant\n{}\n```\n{doc}", match d { Def::Adt(_) | Def::Const(_) | Def::Fn(_) => ai::describe(ck, d), d => ai::def_name(ck, d) }) } (_, Some((s, t))) => format!("```vant\n{}: {}\n```", ck.src.text(s).lines().next().unwrap_or(""), ck.ty_s(t)), _ => return "null".into() };
                format!("{{\"contents\":{{\"kind\":\"markdown\",\"value\":{}}}}}", js(&s))
            }
            "textDocument/definition" => match ai::at(ck, file, off).1.and_then(|(_, d)| ai::name_span(ck, d)) { Some(s) if !ck.src.files[s.file as usize].is_std => format!("{{\"uri\":{},\"range\":{}}}", js(&uri(&ck.src.files[s.file as usize].path)), range(l, s)), _ => "null".into() },
            "textDocument/completion" => {
                let item = |n: &str, k: u32, d: &str| format!("{{\"label\":{},\"kind\":{k},\"detail\":{}}}", js(n), js(d));
                let before = text[..off as usize].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
                let mut v = vec![];
                if let Some(b) = before.strip_suffix('.') {
                    let Some((_, t)) = ck.types_at.iter().filter(|t| t.0.file == file && t.0.end as usize == b.len()).max_by_key(|t| t.0.end - t.0.start) else {
                        let w = b.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
                        if let Some(m) = ck.mods.iter().find(|m| m.name.rsplit('.').next() == Some(w)) { for (n, d) in &m.defs { if !n.starts_with("os_") { v.push(item(n, 3, &ai::describe(ck, *d).lines().next().unwrap_or("").to_string())) } } }
                        return format!("[{}]", v.join(","));
                    };
                    let t = t.strip();
                    if let Some((a, _)) = t.adt() { if let AdtKind::Struct(fs) = &ck.adts[a as usize].kind { for x in fs { v.push(item(&x.name, 5, &ck.ty_s(x.ty))) } } }
                    for (n, fs) in &ck.methods { for x in fs { if Subst_(ck, *x, t) { v.push(item(n, 2, &ai::signature(ck, *x))); break } } }
                } else {
                    v.extend(KEYWORDS.iter().map(|k| item(k, 14, "")));
                    let m = ck.mods.iter().find(|m| m.file == file);
                    for (n, d) in m.iter().flat_map(|m| m.defs.iter()).chain(ck.prelude.iter().filter(|(n, _)| !n.starts_with("rt_") && !n.starts_with("os_") && !n.starts_with("show_"))) { v.push(item(n, match d { Def::Fn(_) => 3, Def::Mod(_) => 9, Def::Const(_) => 21, _ => 22 }, &if let Def::Fn(f) = d { ai::signature(ck, *f) } else { String::new() })) }
                }
                format!("[{}]", v.join(","))
            }
            "textDocument/formatting" => match fmt::format(&text) { Ok(t) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{},\"character\":0}}}},\"newText\":{}}}]", text.lines().count() + 1, js(&t)), Err(_) => "null".into() },
            "textDocument/codeAction" => {
                let (a, b) = (offset(&text, p.get("range").get("start")), offset(&text, p.get("range").get("end")));
                let v: Vec<String> = ck.diags.iter().filter(|d| d.span.file == file && d.span.start <= b && a <= d.span.end).filter_map(|d| d.fix.as_ref()).filter(|f| !f.edits.is_empty()).map(|f| format!("{{\"title\":{},\"kind\":\"quickfix\",\"edit\":{{\"changes\":{{{}:[{}]}}}}}}", js(&f.title), js(p.get("textDocument").get("uri").str()), f.edits.iter().map(|(s, t)| format!("{{\"range\":{},\"newText\":{}}}", range(l, *s), js(t))).collect::<Vec<_>>().join(","))).collect();
                format!("[{}]", v.join(","))
            }
            "textDocument/documentSymbol" => { let v: Vec<String> = ck.fns.iter().filter(|f| f.decl.name_span.file == file).map(|f| format!("{{\"name\":{},\"kind\":{},\"range\":{1},\"selectionRange\":{1}}}", js(&f.decl.name), range(l, f.decl.name_span)).replacen("\"kind\":{", "\"kind\":12,\"x\":{", 1)).collect(); format!("[{}]", v.join(",")) }
            _ => "null".into(),
        }
    }
}
#[allow(non_snake_case)]
fn Subst_(ck: &vantc::program::Ck, f: u32, t: vantc::types::Ty) -> bool { let i = &ck.fns[f as usize]; i.decl.self_conv.is_some() && i.self_ty.is_some_and(|s| vantc::types::Subst::default().unify(s, t)) }

pub fn serve() {
    let mut s = Srv { open: HashMap::new(), last: HashMap::new() };
    let mut i = std::io::stdin().lock();
    loop {
        let mut n = 0;
        loop { let mut h = String::new(); if i.read_line(&mut h).unwrap_or(0) == 0 { return } let h = h.trim(); if h.is_empty() { break } if let Some(v) = h.strip_prefix("Content-Length:") { n = v.trim().parse().unwrap_or(0) } }
        if n > 64 << 20 { return }
        let mut b = vec![0; n]; if i.read_exact(&mut b).is_err() { return }
        let Some(m) = J::parse(&String::from_utf8_lossy(&b)) else { continue };
        let (me, p, id) = (m.get("method").str().to_string(), m.get("params"), m.get("id"));
        match me.as_str() {
            "exit" => return,
            "textDocument/didOpen" => { let d = p.get("textDocument"); let f = path(d.get("uri").str()); s.open.insert(f.clone(), d.get("text").str().into()); s.check(&f) }
            "textDocument/didChange" => { let f = path(p.get("textDocument").get("uri").str()); if let Some(c) = p.get("contentChanges").arr().last() { s.open.insert(f.clone(), c.get("text").str().into()); s.check(&f) } }
            "textDocument/didClose" => { let f = path(p.get("textDocument").get("uri").str()); s.open.remove(&f); s.last.remove(&f); }
            _ if *id == J::Null => {}
            x => { let r = if x == "initialize" { format!("{{\"capabilities\":{{\"textDocumentSync\":1,\"hoverProvider\":true,\"definitionProvider\":true,\"documentFormattingProvider\":true,\"codeActionProvider\":true,\"documentSymbolProvider\":true,\"completionProvider\":{{\"triggerCharacters\":[\".\"]}}}},\"serverInfo\":{{\"name\":\"vant\",\"version\":\"{}\"}}}}", env!("CARGO_PKG_VERSION")) } else { s.answer(x, p) }; s.send(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{r}}}", id.text())) }
        }
    }
}
