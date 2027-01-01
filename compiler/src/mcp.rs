//! Model Context Protocol server: the same questions as `vant ai`, over stdio.
use crate::{Args, answer, run_tests, std_doc, unit};
use std::io::{BufRead, Write};
use vantc::{ai, diag::{EXPLAIN, js}, driver::Target, json::J};

const TOOLS: &[(&str, &str, &[(&str, &str)])] = &[
    ("check", "Find all errors in a Vant program without building it. Returns JSON diagnostics with exact edits for automatic fixes.", &[("file", "a .vant file or a project folder; default: current project")]),
    ("fix", "Apply every automatic fix, then report what is left.", &[("file", "a .vant file or a project folder")]),
    ("outline", "All public types and function signatures of a program, without bodies.", &[("file", "a .vant file or a project folder")]),
    ("symbol", "Where a name is defined, its documentation, who uses it, and which tests reach it.", &[("name", "function, type, `Type.method` or constant"), ("file", "a .vant file or a project folder")]),
    ("context", "The source of one definition plus the signatures of everything it uses.", &[("name", "function, type or `Type.method`"), ("file", "a .vant file or a project folder")]),
    ("impact", "Functions and tests affected by changing a name or a file.", &[("name", "a definition or a file"), ("file", "a .vant file or a project folder")]),
    ("type_at", "The inferred type at a position.", &[("position", "FILE:LINE:COLUMN")]),
    ("test", "Run tests. Give a filter to run only matching ones, or `affected_by` to run those that reach a definition.", &[("file", "a .vant file or a project folder"), ("filter", "part of a test name"), ("affected_by", "a definition or file that changed")]),
    ("std", "Signatures and documentation of the standard library. Without a module: the list of modules.", &[("module", "`core`, `std.fs`, ...")]),
    ("explain", "What an error code means.", &[("code", "such as E0301")]),
];
pub fn serve() {
    let (i, mut o) = (std::io::stdin(), std::io::stdout());
    for line in i.lock().lines() {
        let Ok(line) = line else { return };
        let Some(m) = J::parse(&line) else { continue };
        let id = m.get("id");
        if *id == J::Null { continue }
        let r = match m.get("method").str() {
            "initialize" => Ok(format!("{{\"protocolVersion\":{},\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"vant\",\"version\":\"{}\"}},\"instructions\":\"Call std before using a library function you are not sure about. Call check after every edit; its diagnostics contain exact fixes.\"}}", js(Some(m.get("params").get("protocolVersion").str()).filter(|s| !s.is_empty()).unwrap_or("2025-06-18")), env!("CARGO_PKG_VERSION"))),
            "ping" => Ok("{}".into()),
            "tools/list" => Ok(format!("{{\"tools\":[{}]}}", TOOLS.iter().map(|(n, d, p)| format!("{{\"name\":{},\"description\":{},\"inputSchema\":{{\"type\":\"object\",\"properties\":{{{}}}}}}}", js(n), js(d), p.iter().map(|(k, d)| format!("{}:{{\"type\":\"string\",\"description\":{}}}", js(k), js(d))).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(","))),
            "tools/call" => { let p = m.get("params"); let (t, e) = match call(p.get("name").str(), p.get("arguments")) { Ok(t) => (t, false), Err(t) => (t, true) }; Ok(format!("{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":{e}}}", js(&t))) }
            x => Err(format!("unknown method {x}")),
        };
        let b = match r { Ok(r) => format!("\"result\":{r}"), Err(e) => format!("\"error\":{{\"code\":-32601,\"message\":{}}}", js(&e)) };
        if writeln!(o, "{{\"jsonrpc\":\"2.0\",\"id\":{},{b}}}", id.text()).and_then(|_| o.flush()).is_err() { return }
    }
}
fn call(n: &str, a: &J) -> Result<String, String> {
    let g = |k: &str| Some(a.get(k).str()).filter(|s| !s.is_empty());
    let tg = if cfg!(windows) { Target::Windows } else { Target::Linux };
    let diags = |l: &vantc::driver::Loaded| format!("{{\"ok\":{},\"diagnostics\":[{}]}}", !l.failed(), l.ck.diags.iter().map(|d| l.ck.src.json(d)).collect::<Vec<_>>().join(",\n"));
    match n {
        "check" => Ok(diags(&unit(g("file"))?.load(tg, true, None)?)),
        "fix" => { let u = unit(g("file"))?; let mut n = 0; for _ in 0..5 { let l = u.load(tg, true, None)?; let (f, k) = ai::fixes(&l); if k == 0 { break } n += k; for (i, t) in f { std::fs::write(&l.ck.src.files[i as usize].path, t).map_err(|e| e.to_string())? } } Ok(format!("applied {n} fixes\n{}", diags(&u.load(tg, true, None)?))) }
        "outline" | "symbol" | "context" | "impact" => answer(n, if n == "outline" { g("file") } else { g("name") }, g("file")).map_err(|e| if e.is_empty() { "`name` is required".into() } else { e }),
        "type_at" => answer("type", g("position"), None).map_err(|e| if e.is_empty() { "`position` must be FILE:LINE:COLUMN".into() } else { e }),
        "std" => match g("module") { Some(m) => std_doc(m), None => answer("std", None, None) },
        "explain" => { let c = g("code").unwrap_or("").to_uppercase(); EXPLAIN.iter().find(|e| e.0 == c).map(|e| e.1.to_string()).ok_or("unknown code".into()) }
        "test" => {
            let u = unit(g("file"))?; let mut l = u.load(tg, true, None)?;
            if l.failed() { return Err(diags(&l)) }
            let only: Option<Box<dyn Fn(&str) -> bool>> = if let Some(s) = g("affected_by") { let t: Vec<String> = ai::impact(&l, s).1.iter().map(|t| l.ck.fns[*t as usize].decl.name.clone()).collect(); Some(Box::new(move |n| t.iter().any(|x| x == n))) } else { g("filter").map(|f| { let f = f.to_string(); Box::new(move |n: &str| n.contains(&f)) as _ }) };
            let args = Args { cmd: "test".into(), pos: vec![], rest: vec![], opts: vec![] };
            let r = run_tests(&args, &u, &mut l, only.as_deref())?; let bad: Vec<_> = r.iter().filter(|t| !t.ok).collect();
            Ok(format!("{} passed, {} failed\n{}", r.len() - bad.len(), bad.len(), bad.iter().map(|t| format!("FAIL {} ({})\n{}", t.name, t.place, t.out)).collect::<String>()))
        }
        _ => Err(format!("unknown tool {n}")),
    }
}
