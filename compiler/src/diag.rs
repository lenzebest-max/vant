//! Diagnostics: every error has a stable code, a precise span and, where the
//! fix is certain, machine-applicable edits.
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span { pub file: u32, pub start: u32, pub end: u32 }
impl Span {
    pub fn to(self, o: Span) -> Span { Span { file: self.file, start: self.start.min(o.start), end: self.end.max(o.end) } }
    pub fn tail(self) -> Span { Span { file: self.file, start: self.end, end: self.end } }
    pub fn head(self) -> Span { Span { file: self.file, start: self.start, end: self.start } }
}

#[derive(Clone, Debug)]
pub struct Fix { pub title: String, pub edits: Vec<(Span, String)> }

#[derive(Clone, Debug)]
pub struct Diag {
    pub code: &'static str,
    pub span: Span,
    pub msg: String,
    pub expected: Option<String>,
    pub found: Option<String>,
    pub notes: Vec<(Option<Span>, String)>,
    pub fix: Option<Fix>,
    pub warning: bool,
}
impl Diag {
    pub fn new(code: &'static str, span: Span, msg: impl Into<String>) -> Diag {
        Diag { code, span, msg: msg.into(), expected: None, found: None, notes: vec![], fix: None, warning: false }
    }
    pub fn types(mut self, expected: impl Into<String>, found: impl Into<String>) -> Self { self.expected = Some(expected.into()); self.found = Some(found.into()); self }
    pub fn note(mut self, m: impl Into<String>) -> Self { self.notes.push((None, m.into())); self }
    pub fn note_at(mut self, s: Span, m: impl Into<String>) -> Self { self.notes.push((Some(s), m.into())); self }
    pub fn fix(mut self, title: impl Into<String>, edits: Vec<(Span, String)>) -> Self { self.fix = Some(Fix { title: title.into(), edits }); self }
}

pub struct SourceFile { pub path: String, pub module: String, pub text: String, pub lines: Vec<u32>, pub is_std: bool }
#[derive(Default)]
pub struct Sources { pub files: Vec<SourceFile> }
impl Sources {
    pub fn add(&mut self, path: String, module: String, text: String, is_std: bool) -> u32 {
        let mut lines = vec![0u32];
        for (i, b) in text.bytes().enumerate() { if b == b'\n' { lines.push(i as u32 + 1) } }
        self.files.push(SourceFile { path, module, text, lines, is_std });
        self.files.len() as u32 - 1
    }
    /// One-based line and column.
    pub fn pos(&self, file: u32, off: u32) -> (usize, usize) {
        let f = &self.files[file as usize];
        let l = f.lines.partition_point(|&s| s <= off).max(1) - 1;
        (l + 1, (off - f.lines[l]) as usize + 1)
    }
    pub fn text(&self, s: Span) -> &str { self.files.get(s.file as usize).and_then(|f| f.text.get(s.start as usize..s.end as usize)).unwrap_or("") }
    pub fn loc(&self, s: Span) -> String { let (l, c) = self.pos(s.file, s.start); format!("{}:{}:{}", self.files[s.file as usize].path, l, c) }

    pub fn render(&self, d: &Diag, color: bool) -> String {
        let (red, dim, cyan, bold, rst) = if color { (if d.warning { "\x1b[33m" } else { "\x1b[31m" }, "\x1b[2m", "\x1b[36m", "\x1b[1m", "\x1b[0m") } else { ("", "", "", "", "") };
        let mut o = String::new();
        let (l, c) = self.pos(d.span.file, d.span.start);
        let f = &self.files[d.span.file as usize];
        let _ = writeln!(o, "{red}{}[{}]{rst}{bold}: {}{rst}", if d.warning { "warning" } else { "error" }, d.code, d.msg);
        let _ = writeln!(o, "  {dim}-->{rst} {}:{}:{}", f.path, l, c);
        let line = f.text[f.lines[l - 1] as usize..].lines().next().unwrap_or("");
        let _ = writeln!(o, "{dim}{l:>5} |{rst} {line}");
        let w = (d.span.end.saturating_sub(d.span.start) as usize).clamp(1, line.len().saturating_sub(c - 1).max(1));
        let _ = writeln!(o, "{dim}      |{rst} {}{red}{}{rst}", " ".repeat(c - 1), "^".repeat(w));
        if let (Some(e), Some(g)) = (&d.expected, &d.found) { let _ = writeln!(o, "      {dim}expected{rst} {e}\n      {dim}   found{rst} {g}"); }
        for (s, n) in &d.notes {
            match s { Some(s) => { let _ = writeln!(o, "      {cyan}note{rst} {} ({})", n, self.loc(*s)); } None => { let _ = writeln!(o, "      {cyan}note{rst} {n}"); } }
        }
        if let Some(x) = &d.fix { let _ = writeln!(o, "      {cyan}fix{rst}  {}", x.title); }
        o
    }

    pub fn json(&self, d: &Diag) -> String {
        let (l, c) = self.pos(d.span.file, d.span.start);
        let (el, ec) = self.pos(d.span.file, d.span.end);
        let mut o = format!("{{\"code\":{},\"severity\":{},\"message\":{},\"file\":{},\"line\":{l},\"column\":{c},\"end_line\":{el},\"end_column\":{ec}",
            js(d.code), js(if d.warning { "warning" } else { "error" }), js(&d.msg), js(&self.files[d.span.file as usize].path));
        if let Some(e) = &d.expected { let _ = write!(o, ",\"expected\":{}", js(e)); }
        if let Some(e) = &d.found { let _ = write!(o, ",\"found\":{}", js(e)); }
        if !d.notes.is_empty() {
            let n: Vec<String> = d.notes.iter().map(|(s, m)| match s { Some(s) => js(&format!("{m} ({})", self.loc(*s))), None => js(m) }).collect();
            let _ = write!(o, ",\"notes\":[{}]", n.join(","));
        }
        if let Some(x) = &d.fix {
            let e: Vec<String> = x.edits.iter().map(|(s, t)| {
                let (l, c) = self.pos(s.file, s.start); let (el, ec) = self.pos(s.file, s.end);
                format!("{{\"line\":{l},\"column\":{c},\"end_line\":{el},\"end_column\":{ec},\"start\":{},\"end\":{},\"text\":{}}}", s.start, s.end, js(t))
            }).collect();
            let _ = write!(o, ",\"fix\":{{\"title\":{},\"edits\":[{}]}}", js(&x.title), e.join(","));
        }
        o.push('}');
        o
    }
}

/// Encode a string as JSON.
pub fn js(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if (c as u32) < 32 => { let _ = write!(o, "\\u{:04x}", c as u32); }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub const EXPLAIN: &[(&str, &str)] = &[
    ("E0101", "The text could not be split into tokens: an unknown character, an unterminated string, or a malformed number."),
    ("E0102", "The parser expected something else here. Statements end at the end of the line; conditions take no parentheses; blocks always use braces."),
    ("E0103", "Names follow one fixed convention: types are UpperCamel with at least two characters, values and functions are lower_snake, and a single uppercase letter is always a type parameter."),
    ("E0201", "This name is not defined in the current scope, the current module, or the prelude. Check the spelling or add an import."),
    ("E0202", "The type of this expression does not match what the context requires. Vant widens integers when no value can be lost; every other conversion is written with `as`."),
    ("E0203", "The type has no field or method with this name."),
    ("E0204", "The call passes the wrong number of arguments, or an unknown or repeated argument name."),
    ("E0205", "The type cannot be inferred here. Add a type annotation, for example `var xs: List[int] = []`."),
    ("E0206", "The match does not cover every case. Add the missing arms or a final `_ =>` arm."),
    ("E0207", "A result that may hold an error was ignored. Handle it with `?`, `??`, `!`, `match`, or bind it to a name."),
    ("E0208", "The type argument does not implement the trait that the function requires."),
    ("E0209", "The same name is defined twice in one scope of definitions."),
    ("E0210", "This operation is only allowed inside an `unsafe { }` block, because the compiler cannot prove that it is memory safe."),
    ("E0211", "This statement or expression is not valid in this position."),
    ("E0301", "The value was moved earlier, so this name no longer holds it. Use `.copy()` at the move if both places need the value."),
    ("E0302", "The value is borrowed (a parameter, a field, an element or a view), but this position needs to own it. Write `.copy()` to allocate a new one, or take the parameter as `own`."),
    ("E0303", "The value is immutable. Declare it with `var`, or take the parameter as `mut`."),
    ("E0304", "The value is changed or moved while a view of it is still in use. Finish using the view first, or copy it."),
    ("E0305", "A function may only return a view of its parameters. This view points at a value that is destroyed when the function returns."),
    ("E0306", "A `mut` argument must be the only access to that value during the call."),
    ("E0307", "A closure that runs on several threads, or that is kept in a variable, may not change captured variables. Return values instead, for example with `thread.map`."),
];
