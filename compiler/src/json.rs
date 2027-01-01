//! A small JSON reader for the language server and the agent interface.
use crate::diag::js;
#[derive(Clone, Debug, PartialEq)]
pub enum J { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }
impl J {
    pub fn get(&self, k: &str) -> &J { if let J::Obj(v) = self { if let Some(x) = v.iter().find(|x| x.0 == k) { return &x.1 } } &J::Null }
    pub fn str(&self) -> &str { if let J::Str(s) = self { s } else { "" } }
    pub fn num(&self) -> usize { if let J::Num(n) = self { *n as usize } else { 0 } }
    pub fn arr(&self) -> &[J] { if let J::Arr(v) = self { v } else { &[] } }
    pub fn text(&self) -> String {
        match self {
            J::Null => "null".into(), J::Bool(b) => b.to_string(), J::Num(n) => n.to_string(), J::Str(s) => js(s),
            J::Arr(v) => format!("[{}]", v.iter().map(J::text).collect::<Vec<_>>().join(",")),
            J::Obj(v) => format!("{{{}}}", v.iter().map(|(k, x)| format!("{}:{}", js(k), x.text())).collect::<Vec<_>>().join(",")),
        }
    }
    pub fn parse(s: &str) -> Option<J> { let b = s.as_bytes(); let mut i = 0; let v = val(b, &mut i, 0)?; ws(b, &mut i); (i == b.len()).then_some(v) }
}
fn ws(b: &[u8], i: &mut usize) { while b.get(*i).is_some_and(|c| c.is_ascii_whitespace()) { *i += 1 } }
fn val(b: &[u8], i: &mut usize, d: u32) -> Option<J> {
    if d > 200 { return None }
    ws(b, i);
    match *b.get(*i)? {
        b'{' => { *i += 1; let mut v = vec![]; loop { ws(b, i); if *b.get(*i)? == b'}' { *i += 1; return Some(J::Obj(v)) } if !v.is_empty() { if b[*i] != b',' { return None } *i += 1; ws(b, i) } let k = string(b, i)?; ws(b, i); if *b.get(*i)? != b':' { return None } *i += 1; v.push((k, val(b, i, d + 1)?)) } }
        b'[' => { *i += 1; let mut v = vec![]; loop { ws(b, i); if *b.get(*i)? == b']' { *i += 1; return Some(J::Arr(v)) } if !v.is_empty() { if b[*i] != b',' { return None } *i += 1 } v.push(val(b, i, d + 1)?) } }
        b'"' => string(b, i).map(J::Str),
        b't' if b[*i..].starts_with(b"true") => { *i += 4; Some(J::Bool(true)) } b'f' if b[*i..].starts_with(b"false") => { *i += 5; Some(J::Bool(false)) } b'n' if b[*i..].starts_with(b"null") => { *i += 4; Some(J::Null) }
        _ => { let a = *i; while b.get(*i).is_some_and(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) { *i += 1 } std::str::from_utf8(&b[a..*i]).ok()?.parse().ok().map(J::Num) }
    }
}
fn string(b: &[u8], i: &mut usize) -> Option<String> {
    if *b.get(*i)? != b'"' { return None } *i += 1;
    let mut o: Vec<u8> = vec![];
    let hex = |b: &[u8], i: &mut usize| -> Option<u32> { let h = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?; *i += 4; u32::from_str_radix(h, 16).ok() };
    loop {
        let c = *b.get(*i)?; *i += 1;
        match c {
            b'"' => return String::from_utf8(o).ok(),
            b'\\' => { let e = *b.get(*i)?; *i += 1; match e { b'n' => o.push(b'\n'), b't' => o.push(b'\t'), b'r' => o.push(b'\r'), b'b' => o.push(8), b'f' => o.push(12), b'u' => { let mut x = hex(b, i)?; if (0xD800..0xDC00).contains(&x) && b[*i..].starts_with(b"\\u") { *i += 2; x = 0x10000 + ((x - 0xD800) << 10) + hex(b, i)?.wrapping_sub(0xDC00) } o.extend(char::from_u32(x).unwrap_or('\u{FFFD}').to_string().bytes()) } e => o.push(e) } }
            c => o.push(c),
        }
    }
}
