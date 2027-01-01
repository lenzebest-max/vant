//! Answers questions about a program in few words, for AI agents and editors.
use crate::{diag::*, driver::Loaded, program::*, types::*};
use std::{collections::{BTreeSet, HashSet}, fmt::Write};

pub fn fn_name(ck: &Ck, f: u32) -> String {
    let i = &ck.fns[f as usize];
    if i.test { return format!("test \"{}\"", i.decl.name) }
    let m = &ck.mods[i.module as usize].name;
    let p = if m == "main" || m == "core" || m.starts_with("os_") { String::new() } else { format!("{m}.") };
    match i.self_ty { Some(t) => { let s = ck.ty_s(t); format!("{p}{}.{}", s.split('[').next().unwrap(), i.decl.name) } None => format!("{p}{}", i.decl.name) }
}
pub fn signature(ck: &Ck, f: u32) -> String {
    let d = &ck.fns[f as usize].decl;
    let end = d.body.as_ref().map_or(d.span.end, |b| b.span.start);
    let s = ck.src.text(Span { end, ..d.span }).trim().trim_end_matches('{').trim_end_matches('=').trim();
    s.split('\n').map(str::trim).collect::<Vec<_>>().join(" ")
}
fn def_span(ck: &Ck, d: Def) -> Option<Span> { Some(match d { Def::Fn(f) => ck.fns[f as usize].decl.span, Def::Adt(a) => ck.adts[a as usize].decl.span, Def::Trait(t) => ck.traits[t as usize].0.span, Def::Const(c) => ck.consts[c as usize].decl.span, Def::Mod(_) => return None }) }
pub fn name_span(ck: &Ck, d: Def) -> Option<Span> { Some(match d { Def::Fn(f) => ck.fns[f as usize].decl.name_span, Def::Adt(a) => ck.adts[a as usize].decl.name_span, Def::Trait(t) => ck.traits[t as usize].0.name_span, Def::Const(c) => ck.consts[c as usize].decl.name_span, Def::Mod(m) => Span { file: ck.mods[m as usize].file, start: 0, end: 0 } }) }
pub fn def_name(ck: &Ck, d: Def) -> String { match d { Def::Fn(f) => fn_name(ck, f), Def::Adt(a) => ck.adts[a as usize].name.clone(), Def::Trait(t) => ck.traits[t as usize].0.name.clone(), Def::Const(c) => ck.consts[c as usize].decl.name.clone(), Def::Mod(m) => ck.mods[m as usize].name.clone() } }
pub fn doc(ck: &Ck, d: Def) -> String { match d { Def::Fn(f) => ck.fns[f as usize].decl.doc.clone(), Def::Adt(a) => ck.adts[a as usize].decl.doc.clone(), Def::Trait(t) => ck.traits[t as usize].0.doc.clone(), Def::Const(c) => ck.consts[c as usize].decl.doc.clone(), _ => String::new() } }
pub fn describe(ck: &Ck, d: Def) -> String { match d { Def::Fn(f) => signature(ck, f), Def::Mod(m) => format!("module {}", ck.mods[m as usize].name), d => def_span(ck, d).map_or(String::new(), |s| ck.src.text(s).to_string()) } }

/// The public surface of one module.
pub fn module(ck: &Ck, m: u32, docs: bool) -> String {
    let mut o = String::new();
    let hidden = |n: &str| n.starts_with("rt_") || n.starts_with("os_") || n.starts_with("show_") || n.starts_with("hash_") || n.starts_with('_') || n.starts_with("RT_");
    let note = |o: &mut String, d: &str, ind: &str| if docs { for l in d.lines().filter(|l| !l.starts_with('@')) { let _ = writeln!(o, "{ind}/// {l}"); } };
    for c in ck.consts.iter().filter(|c| c.module == m && !c.decl.is_static && !hidden(&c.decl.name)) { note(&mut o, &c.decl.doc, ""); let _ = writeln!(o, "{}", ck.src.text(c.decl.span)); }
    for a in ck.adts.iter().filter(|a| a.module == m && !a.decl.private && a.name != "Str" && a.name != "Heap") {
        if ck.mods[m as usize].is_std && matches!(a.name.as_str(), "List" | "Map" | "Set" | "Shared") { note(&mut o, &a.decl.doc, ""); let _ = writeln!(o, "struct {}[{}]", a.name, a.decl.params.join(", ")); } else { let _ = writeln!(o, "{}", ck.src.text(a.decl.span)); }
    }
    for (t, _) in ck.traits.iter().filter(|t| t.1 == m) { let _ = writeln!(o, "{}", ck.src.text(t.span)); }
    let mut last: Option<String> = None;
    let mut fs: Vec<u32> = (0..ck.fns.len() as u32).filter(|f| { let i = &ck.fns[*f as usize]; i.module == m && !i.test && i.ext.is_none() && !i.decl.private && !hidden(&i.decl.name) }).collect();
    fs.sort_by_key(|f| ck.fns[*f as usize].decl.span.start);
    for f in fs {
        let i = &ck.fns[f as usize];
        let t = i.self_ty.map(|t| ck.ty_s(t));
        if i.trait_.is_some() && ck.src.text(i.decl.span).is_empty() { continue }
        if t != last { if last.is_some() { o.push_str("}\n") } if let Some(t) = &t { let _ = writeln!(o, "impl {t} {{"); } last = t.clone(); }
        let ind = if t.is_some() { "    " } else { "" };
        note(&mut o, &i.decl.doc, ind);
        let _ = writeln!(o, "{ind}{}", signature(ck, f));
    }
    if last.is_some() { o.push_str("}\n") }
    o
}
pub fn outline(l: &Loaded) -> String {
    let ck = &l.ck; let mut o = String::new();
    for &m in &l.user {
        let md = &ck.mods[m as usize];
        let _ = writeln!(o, "// {} ({})", md.name, ck.src.files[md.file as usize].path);
        o += &module(ck, m, false);
        let t: Vec<_> = l.tests().into_iter().filter(|t| ck.fns[*t as usize].module == m).map(|t| ck.fns[t as usize].decl.name.clone()).collect();
        if !t.is_empty() { let _ = writeln!(o, "// tests: {}", t.join(", ")); }
    }
    o
}
/// Find definitions by `name`, `Type.method` or `module.name`.
pub fn find(ck: &Ck, q: &str) -> Vec<Def> {
    let mut v = vec![];
    for f in 0..ck.fns.len() as u32 { let n = fn_name(ck, f); if n == q || n.ends_with(&format!(".{q}")) || ck.fns[f as usize].test && ck.fns[f as usize].decl.name == q { v.push(Def::Fn(f)) } }
    for (i, a) in ck.adts.iter().enumerate() { if a.name == q || format!("{}.{}", ck.mods[a.module as usize].name, a.name) == q { v.push(Def::Adt(i as u32)) } }
    for (i, t) in ck.traits.iter().enumerate() { if t.0.name == q { v.push(Def::Trait(i as u32)) } }
    for (i, c) in ck.consts.iter().enumerate() { if c.decl.name == q { v.push(Def::Const(i as u32)) } }
    let std = |d: &Def| def_span(ck, *d).is_some_and(|s| ck.src.files[s.file as usize].is_std);
    if v.iter().any(|d| !std(d)) { v.retain(|d| !std(d)) }
    v
}
/// Every function that directly or indirectly depends on the given definitions.
pub fn dependents(ck: &Ck, start: &[Def]) -> BTreeSet<u32> {
    let mut seen: HashSet<Def> = start.iter().copied().collect();
    let mut out = BTreeSet::new();
    loop {
        let add: Vec<u32> = ck.refs.iter().filter(|(f, d)| seen.contains(d) && !seen.contains(&Def::Fn(*f))).map(|x| x.0).collect();
        if add.is_empty() { return out }
        for f in add { seen.insert(Def::Fn(f)); out.insert(f); }
    }
}
fn list(v: &[String]) -> String { if v.is_empty() { "none".into() } else { v.join(", ") } }
pub fn symbol(ck: &Ck, q: &str) -> String {
    let v = find(ck, q);
    if v.is_empty() { return format!("no definition named `{q}`") }
    let mut o = String::new();
    for d in v {
        let Some(s) = name_span(ck, d) else { continue };
        let _ = writeln!(o, "{}", ck.src.loc(s));
        for l in doc(ck, d).lines().filter(|l| !l.starts_with('@')) { let _ = writeln!(o, "/// {l}"); }
        let _ = writeln!(o, "{}", describe(ck, d));
        let mut by: Vec<String> = ck.refs.iter().filter(|r| r.1 == d).map(|r| fn_name(ck, r.0)).collect(); by.sort(); by.dedup();
        let _ = writeln!(o, "used by: {}", list(&by));
        if let Def::Fn(f) = d { let mut u: Vec<String> = ck.refs.iter().filter(|r| r.0 == f).map(|r| def_name(ck, r.1)).collect(); u.sort(); u.dedup(); let _ = writeln!(o, "uses: {}", list(&u)); }
        if let Def::Adt(a) = d { let mut ms: Vec<String> = (0..ck.fns.len() as u32).filter(|f| ck.fns[*f as usize].self_ty.and_then(|t| t.adt()).is_some_and(|x| x.0 == a)).map(|f| signature(ck, f)).collect(); ms.sort(); if !ms.is_empty() { let _ = writeln!(o, "methods:\n  {}", ms.join("\n  ")); } }
        let t: Vec<String> = dependents(ck, &[d]).into_iter().filter(|f| ck.fns[*f as usize].test).map(|f| ck.fns[f as usize].decl.name.clone()).collect();
        let _ = writeln!(o, "tests: {}", list(&t));
    }
    o
}
/// The full source of a definition and the signatures of everything it uses.
pub fn context(ck: &Ck, q: &str) -> String {
    let v = find(ck, q);
    if v.is_empty() { return format!("no definition named `{q}`") }
    let mut o = String::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for d in &v {
        let Some(s) = def_span(ck, *d) else { continue };
        let _ = writeln!(o, "// {}\n{}", ck.src.loc(s), ck.src.text(s));
        if let Def::Fn(f) = d { for (_, r) in ck.refs.iter().filter(|r| r.0 == *f) { if def_span(ck, *r).is_some_and(|s| !ck.src.files[s.file as usize].is_std) { used.insert(match r { Def::Fn(f) => format!("{}: {}", fn_name(ck, *f), signature(ck, *f)), r => describe(ck, *r) }); } } }
    }
    if !used.is_empty() { o += "// uses\n"; for u in used { let _ = writeln!(o, "{u}"); } }
    o
}
/// What could break when a symbol or a whole file changes.
pub fn impact(l: &Loaded, q: &str) -> (Vec<String>, Vec<u32>) {
    let ck = &l.ck;
    let defs: Vec<Def> = if let Some(m) = (0..ck.mods.len()).find(|m| ck.src.files[ck.mods[*m].file as usize].path.ends_with(q) || ck.mods[*m].name == q) {
        let in_ = |s: Span| s.file == ck.mods[m].file;
        (0..ck.fns.len() as u32).map(Def::Fn).chain((0..ck.adts.len() as u32).map(Def::Adt)).chain((0..ck.consts.len() as u32).map(Def::Const)).filter(|d| def_span(ck, *d).is_some_and(in_)).collect()
    } else { find(ck, q) };
    let mut all = dependents(ck, &defs);
    for d in &defs { if let Def::Fn(f) = d { if ck.fns[*f as usize].test { all.insert(*f); } } }
    let (t, f): (Vec<u32>, Vec<u32>) = all.into_iter().partition(|f| ck.fns[*f as usize].test);
    (f.into_iter().map(|f| fn_name(ck, f)).collect(), t)
}
pub fn impact_text(l: &Loaded, q: &str) -> String {
    let (f, t) = impact(l, q);
    let t: Vec<String> = t.iter().map(|t| l.ck.fns[*t as usize].decl.name.clone()).collect();
    format!("affected functions: {}\ntests to run: {}\n", list(&f), list(&t))
}
/// The inferred type at a position, and the definition used there.
pub fn at(ck: &Ck, file: u32, off: u32) -> (Option<(Span, Ty)>, Option<(Span, Def)>) {
    let hit = |s: &Span| s.file == file && s.start <= off && off <= s.end;
    (ck.types_at.iter().filter(|t| hit(&t.0)).min_by_key(|t| t.0.end - t.0.start).copied(), ck.uses_at.iter().filter(|t| hit(&t.0)).min_by_key(|t| t.0.end - t.0.start).copied())
}
/// Apply every automatic fix. Returns the new texts of the changed files.
pub fn fixes(l: &Loaded) -> (Vec<(u32, String)>, usize) {
    let mut e: Vec<&(Span, String)> = vec![]; let mut n = 0;
    for d in &l.ck.diags { if let Some(f) = &d.fix { if !f.edits.is_empty() && f.edits.iter().all(|x| !l.ck.src.files[x.0.file as usize].is_std && !e.iter().any(|y| y.0.file == x.0.file && y.0.start <= x.0.end && x.0.start <= y.0.end)) { e.extend(&f.edits); n += 1 } } }
    e.sort_by_key(|x| (x.0.file, std::cmp::Reverse(x.0.start)));
    let mut out: Vec<(u32, String)> = vec![];
    for (s, t) in e { if out.last().is_none_or(|o| o.0 != s.file) { out.push((s.file, l.ck.src.files[s.file as usize].text.clone())) } out.last_mut().unwrap().1.replace_range(s.start as usize..s.end as usize, t) }
    (out, n)
}
