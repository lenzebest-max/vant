//! Tokens. Newlines end statements, except inside `(` and `[`, after a binary
//! operator or comma, and before a line that starts with `.` or `??`.
use crate::diag::{Diag, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum T {
    Ident(String), Upper(String), Int(u64), Float(f64), Char(u32),
    Str(Vec<Part>), Doc(String),
    P(&'static str), K(&'static str),
    Nl, Eof,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Part { Lit(String), Expr(Vec<Token>, String) }
#[derive(Clone, Debug, PartialEq)]
pub struct Token { pub t: T, pub span: Span }

pub const KEYWORDS: &[&str] = &["fn", "let", "var", "if", "else", "while", "for", "in", "match", "return", "break", "continue", "struct", "enum", "trait", "impl", "import",
    "const", "static", "test", "extern", "export", "unsafe", "true", "false", "none", "and", "or", "not", "as", "mut", "own", "move", "view", "self", "fail", "assert", "private", "requires", "ensures", "sync"];
const PUNCT: &[&str] = &["<<=", ">>=", "..=", "->", "=>", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "..", "??", "+%", "-%", "*%",
    "+", "-", "*", "/", "%", "=", "<", ">", "&", "|", "^", "~", "!", "?", ".", ",", ":", "(", ")", "[", "]", "{", "}"];

pub struct Lexer<'a> { s: &'a [u8], i: usize, file: u32, pub diags: Vec<Diag> }

pub fn lex(src: &str, file: u32) -> (Vec<Token>, Vec<Diag>) {
    let mut lx = Lexer { s: src.as_bytes(), i: 0, file, diags: vec![] };
    let toks = lx.run(src.len());
    (toks, lx.diags)
}

impl<'a> Lexer<'a> {
    fn sp(&self, a: usize) -> Span { Span { file: self.file, start: a as u32, end: self.i as u32 } }
    fn err(&mut self, a: usize, m: impl Into<String>) { let s = self.sp(a); self.diags.push(Diag::new("E0101", s, m)); }

    fn run(&mut self, end: usize) -> Vec<Token> {
        let mut out: Vec<Token> = vec![];
        let mut nest: Vec<u8> = vec![];
        while self.i < end {
            let c = self.s[self.i];
            let a = self.i;
            if c == b'\n' {
                self.i += 1;
                if nest.last().is_some_and(|&n| n != b'{') { continue }
                let cont = match out.last().map(|t| &t.t) {
                    None | Some(T::Nl) => true,
                    Some(T::P(p)) => matches!(*p, "+" | "-" | "*" | "/" | "%" | "=" | "<" | ">" | "&" | "|" | "^" | "==" | "!=" | "<=" | ">=" | "&&" | "??" | "," | "->" | "=>" | "." | "+=" | "-=" | "*=" | "/=" | "<<" | ">>" | "+%" | "-%" | "*%" | ":"),
                    Some(T::K(k)) => matches!(*k, "and" | "or" | "not" | "in" | "as" | "else"),
                    _ => false,
                };
                if !cont { out.push(Token { t: T::Nl, span: self.sp(a) }) }
                continue;
            }
            if c == b' ' || c == b'\t' || c == b'\r' { self.i += 1; continue }
            if c == b'/' && self.s.get(self.i + 1) == Some(&b'/') {
                let doc = self.s.get(self.i + 2) == Some(&b'/');
                while self.i < end && self.s[self.i] != b'\n' { self.i += 1 }
                if doc {
                    let t = String::from_utf8_lossy(&self.s[a + 3..self.i]).trim().to_string();
                    out.push(Token { t: T::Doc(t), span: self.sp(a) });
                    if self.i < end { self.i += 1 }
                }
                continue;
            }
            // A line that starts with `.name` or `??` continues the previous statement.
            if (c == b'.' && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_lowercase()) || c == b'?' && self.s.get(self.i + 1) == Some(&b'?')) && matches!(out.last(), Some(Token { t: T::Nl, .. })) {
                // `.variant` at the start of a match arm is a pattern; the parser needs the newline there.
                // `.variant` values also start with a dot, so only a deeper indented line continues.
                let chain = c == b'?' || !self.line_has_arrow(a, end) && self.indent(a) > self.indent(Self::statement(out_without_nl(&out)));
                if chain { out.pop(); }
            }
            if c.is_ascii_digit() { let t = self.number(end); out.push(Token { t, span: self.sp(a) }); continue }
            if c == b'"' || c == b'r' && { let mut j = self.i + 1; while self.s.get(j) == Some(&b'#') { j += 1 } self.s.get(j) == Some(&b'"') } {
                let t = self.string(end); out.push(Token { t, span: self.sp(a) }); continue
            }
            if c == b'\'' {
                self.i += 1;
                let ch = self.ch(end);
                if self.s.get(self.i) == Some(&b'\'') { self.i += 1 } else { self.err(a, "unterminated character literal") }
                out.push(Token { t: T::Char(ch), span: self.sp(a) }); continue
            }
            if c.is_ascii_alphabetic() || c == b'_' {
                while self.i < end && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') { self.i += 1 }
                let w = std::str::from_utf8(&self.s[a..self.i]).unwrap();
                let t = if let Some(k) = KEYWORDS.iter().find(|k| **k == w) { T::K(k) }
                    else if w.as_bytes()[0].is_ascii_uppercase() && !(w.len() > 1 && w.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')) { T::Upper(w.into()) }
                    else { T::Ident(w.into()) };
                out.push(Token { t, span: self.sp(a) }); continue
            }
            if let Some(p) = PUNCT.iter().find(|p| self.s[self.i..end].starts_with(p.as_bytes())) {
                self.i += p.len();
                match *p {
                    "(" | "[" | "{" => nest.push(p.as_bytes()[0]),
                    ")" | "]" | "}" => { nest.pop(); }
                    _ => {}
                }
                out.push(Token { t: T::P(p), span: self.sp(a) }); continue
            }
            self.i += 1;
            while self.i < end && self.s[self.i] & 0xC0 == 0x80 { self.i += 1 }
            if c == b';' { let s = self.sp(a); self.diags.push(Diag::new("E0101", s, "statements end at the end of the line; `;` is not used").fix("remove the semicolon", vec![(s, String::new())])); }
            else if c == b'#' { self.err(a, "comments start with `//`") }
            else { let m = format!("unexpected character `{}`", String::from_utf8_lossy(&self.s[a..self.i])); self.err(a, m) }
        }
        out.push(Token { t: T::Nl, span: self.sp(self.i) });
        out.push(Token { t: T::Eof, span: self.sp(self.i) });
        out
    }

    /// Column of the first visible character on the line of `at`.
    fn indent(&self, at: usize) -> usize {
        let st = self.s[..at].iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
        self.s[st..].iter().take_while(|c| **c == b' ' || **c == b'\t').count()
    }
    /// Where the statement that ends with the last token starts.
    fn statement(t: &[Token]) -> usize {
        let i = t.iter().rposition(|t| matches!(t.t, T::Nl | T::Doc(_) | T::P("{"))).map_or(0, |i| i + 1);
        t.get(i).or(t.last()).map_or(0, |t| t.span.start as usize)
    }
    fn skip_indent(&mut self, n: usize) { let mut k = 0; while k < n && matches!(self.s.get(self.i), Some(b' ' | b'\t')) { self.i += 1; k += 1 } }
    fn line_has_arrow(&self, a: usize, end: usize) -> bool {
        // Only a top-level `=>` marks a match arm: closures use `|x|`, so this is unambiguous.
        let mut i = a; let mut q = false;
        while i + 1 < end && self.s[i] != b'\n' {
            if self.s[i] == b'"' && self.s[i - 1] != b'\\' { q = !q }
            if !q && self.s[i] == b'=' && self.s[i + 1] == b'>' { return true }
            i += 1
        }
        false
    }

    fn number(&mut self, end: usize) -> T {
        let a = self.i;
        let radix = match self.s.get(a..(a + 2).min(end)) { Some(b"0x") => 16, Some(b"0b") => 2, Some(b"0o") => 8, _ => 10 };
        if radix != 10 {
            self.i += 2;
            let b = self.i;
            while self.i < end && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') { self.i += 1 }
            let t: String = self.s[b..self.i].iter().filter(|&&c| c != b'_').map(|&c| c as char).collect();
            return match u64::from_str_radix(&t, radix) { Ok(v) => T::Int(v), Err(_) => { self.err(a, "invalid number"); T::Int(0) } };
        }
        let mut fl = false;
        while self.i < end {
            let c = self.s[self.i];
            if c.is_ascii_digit() || c == b'_' { self.i += 1 }
            else if c == b'.' && !fl && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit()) { fl = true; self.i += 1 }
            else if (c == b'e' || c == b'E') && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit() || *c == b'-' || *c == b'+') { fl = true; self.i += 2 }
            else { break }
        }
        let t: String = self.s[a..self.i].iter().filter(|&&c| c != b'_').map(|&c| c as char).collect();
        if self.i < end && (self.s[self.i].is_ascii_alphabetic()) { while self.i < end && self.s[self.i].is_ascii_alphanumeric() { self.i += 1 } self.err(a, "numbers have no type suffix; write `x as u8` or annotate the type"); }
        if fl { T::Float(t.parse().unwrap_or(0.0)) } else { match t.parse() { Ok(v) => T::Int(v), Err(_) => { self.err(a, "integer literal is too large"); T::Int(0) } } }
    }

    fn ch(&mut self, end: usize) -> u32 {
        if self.i >= end { return 0 }
        if self.s[self.i] == b'\\' {
            let a = self.i;
            self.i += 2;
            return match self.s.get(self.i - 1) {
                Some(b'n') => 10, Some(b't') => 9, Some(b'r') => 13, Some(b'0') => 0, Some(b'e') => 27,
                Some(c @ (b'\\' | b'"' | b'\'' | b'{' | b'}')) => *c as u32,
                Some(b'x') => { let h = std::str::from_utf8(self.s.get(self.i..self.i + 2).unwrap_or(b"")).unwrap_or(""); let v = u32::from_str_radix(h, 16).unwrap_or(0); self.i += 2; v }
                Some(b'u') if self.s.get(self.i) == Some(&b'{') => {
                    let b = self.i + 1;
                    while self.i < end && self.s[self.i] != b'}' { self.i += 1 }
                    let h = std::str::from_utf8(&self.s[b..self.i]).unwrap_or(""); self.i += 1;
                    u32::from_str_radix(h, 16).unwrap_or(0xFFFD)
                }
                _ => { self.err(a, "unknown escape; use \\n \\t \\r \\0 \\\\ \\\" \\{ \\x41 or \\u{1F600}"); 0 }
            };
        }
        let b = self.s[self.i];
        let n = if b < 0x80 { 1 } else if b < 0xE0 { 2 } else if b < 0xF0 { 3 } else { 4 };
        let r = std::str::from_utf8(self.s.get(self.i..self.i + n).unwrap_or(b"")).ok().and_then(|s| s.chars().next()).map_or(0xFFFD, |c| c as u32);
        self.i += n;
        r
    }

    fn string(&mut self, end: usize) -> T {
        let a = self.i;
        let raw = self.s[self.i] == b'r';
        if raw { self.i += 1 }
        // `r#"..."#` may contain quotes.
        let mut hashes = 0;
        while raw && self.s[self.i] == b'#' { hashes += 1; self.i += 1 }
        let triple = self.s[self.i..end].starts_with(b"\"\"\"");
        let n = if triple { 3 } else { 1 };
        self.i += n;
        let mut q = vec![b'"'; n]; q.resize(n + hashes, b'#');
        let q = &q[..];
        if triple && self.s.get(self.i) == Some(&b'\r') { self.i += 1 }
        if triple && self.s.get(self.i) == Some(&b'\n') { self.i += 1 }
        // Lines of a `"""` text are indented relative to its closing quotes.
        let mut strip = 0;
        if triple {
            if let Some(e) = (self.i..end).find(|&j| self.s[j..end].starts_with(q) && self.s[j - 1] != b'\\') {
                let l = self.s[..e].iter().rposition(|c| *c == b'\n').map_or(0, |x| x + 1);
                if l > a && self.s[l..e].iter().all(|c| *c == b' ' || *c == b'\t') { strip = e - l }
            }
            self.skip_indent(strip);
        }
        let mut parts = vec![];
        let mut cur: Vec<u8> = vec![];
        loop {
            if self.i >= end || (!triple && self.s[self.i] == b'\n') { self.err(a, "unterminated string"); break }
            if self.s[self.i..end].starts_with(q) { self.i += q.len(); break }
            let c = self.s[self.i];
            if c == b'\r' { self.i += 1; continue }
            if triple && c == b'\n' {
                self.i += 1; self.skip_indent(strip);
                // The line break before the closing quotes is not part of the text.
                if !self.s[self.i..end].starts_with(q) { cur.push(c) }
                continue;
            }
            if raw { cur.push(c); self.i += 1; continue }
            if (c == b'{' || c == b'}') && self.s.get(self.i + 1) == Some(&c) { cur.push(c); self.i += 2; continue }
            if c == b'{' {
                let b = self.i;
                self.i += 1;
                // Find the matching brace, skipping nested strings.
                let (mut d, mut j, mut colon) = (0i32, self.i, None);
                while j < end {
                    match self.s[j] {
                        b'"' => { j += 1; while j < end && self.s[j] != b'"' && self.s[j] != b'\n' { if self.s[j] == b'\\' { j += 1 } j += 1 } }
                        b'(' | b'[' | b'{' => d += 1,
                        b')' | b']' => d -= 1,
                        b'}' => { if d == 0 { break } d -= 1 }
                        b':' if d == 0 && colon.is_none() => colon = Some(j),
                        b'\n' if !triple => { j = end; break }
                        _ => {}
                    }
                    j += 1;
                }
                if j >= end { self.err(b, "unterminated `{` in string; write `\\{` for a literal brace"); while self.i < end && self.s[self.i] != b'\n' { self.i += 1 } break }
                if !cur.is_empty() { parts.push(Part::Lit(String::from_utf8_lossy(&cur).into_owned())); cur.clear() }
                let e = colon.unwrap_or(j);
                let toks = self.run(e);
                let spec = colon.map_or(String::new(), |c| String::from_utf8_lossy(&self.s[c + 1..j]).into_owned());
                parts.push(Part::Expr(toks.into_iter().filter(|t| t.t != T::Nl).collect(), spec));
                self.i = j + 1;
                continue;
            }
            if c == b'}' { let b = self.i; self.i += 1; self.err(b, "write `\\}` for a literal brace in a string"); continue }
            if c == b'\\' {
                let bytes = self.s.get(self.i + 1) == Some(&b'x');
                let ch = self.ch(end);
                if bytes { cur.push(ch as u8) } else { cur.extend(char::from_u32(ch).unwrap_or('\u{FFFD}').to_string().as_bytes()) }
                continue
            }
            cur.push(c); self.i += 1;
        }
        if !cur.is_empty() || parts.is_empty() { parts.push(Part::Lit(String::from_utf8_lossy(&cur).into_owned())) }
        T::Str(parts)
    }
}
fn out_without_nl(t: &[Token]) -> &[Token] { &t[..t.len() - 1] }
