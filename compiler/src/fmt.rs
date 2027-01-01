//! The formatter. There is exactly one style and there are no options.
//! It changes only white space, so it can never change the meaning.
use crate::lexer::{lex, Token, T};

pub fn format(src: &str) -> Result<String, String> {
    let src = src.replace("\r\n", "\n").replace('\t', "    ");
    let (toks, d) = lex(&src, 0);
    if let Some(d) = d.iter().find(|d| !d.warning) { return Err(d.msg.clone()) }
    let toks: Vec<Token> = toks.into_iter().filter(|t| !matches!(t.t, T::Nl | T::Eof | T::Doc(_))).collect();
    let mut out = String::new();
    let (mut depth, mut i, mut pos, mut blank) = (0i32, 0usize, 0usize, 0);
    let mut stack: Vec<(i32, bool)> = vec![];
    let mut cont = false;
    while pos < src.len() {
        let end = src[pos..].find('\n').map_or(src.len(), |e| pos + e);
        let first = i;
        while i < toks.len() && (toks[i].span.start as usize) < end.max(pos + 1) && (toks[i].span.start as usize) >= pos { i += 1 }
        let line = &toks[first..i];
        // A text can span several lines: copy it unchanged.
        let end = match line.last() { Some(t) if t.span.end as usize > end => { let e = t.span.end as usize; src[e..].find('\n').map_or(src.len(), |x| e + x) } _ => end };
        while i < toks.len() && (toks[i].span.start as usize) < end { i += 1 }
        let line = &toks[first..i];
        let code_end = line.last().map_or(pos, |t| t.span.end as usize);
        let comment = src[code_end..end].trim();
        pos = end + 1;
        if line.is_empty() && comment.is_empty() { blank += 1; continue }
        let closing = line.iter().take_while(|t| matches!(t.t, T::P(")" | "]" | "}"))).count();
        let mut ind = depth;
        for k in 0..closing { if stack.len() > k { ind = stack[stack.len() - 1 - k].0 } }
        if blank > 0 && !out.is_empty() && closing == 0 && !out.ends_with("{\n") { out.push('\n') }
        blank = 0;
        let chain = closing == 0 && line.first().is_some_and(|t| matches!(t.t, T::P("." | "??"))) && first > 0 && cont_dot(&src, line, &toks[first - 1]);
        let clause = line.first().is_some_and(|t| matches!(t.t, T::K("requires" | "ensures")));
        out.push_str(&"    ".repeat((ind + (chain || cont || clause) as i32).max(0) as usize));
        for (j, t) in line.iter().enumerate() {
            if j > 0 && space(line, j, &src) { out.push(' ') }
            out.push_str(&src[t.span.start as usize..t.span.end as usize]);
            match t.t {
                T::P("(" | "[" | "{") => { stack.push((depth, false)); }
                T::P(")" | "]" | "}") => { if let Some((d, _)) = stack.pop() { depth = d } }
                _ => {}
            }
        }
        // Several brackets opened on one line indent only once.
        let open = stack.iter().filter(|s| s.0 == ind).count();
        depth = if open > 0 { ind + 1 } else { stack.last().map_or(0, |s| s.0 + 1) };
        if stack.is_empty() { depth = 0 }
        cont = line.last().is_some_and(|t| matches!(t.t, T::P("=" | "+" | "-" | "*" | "/" | "==" | "!=" | "??" | "=>" | "->") | T::K("and" | "or"))) && comment.is_empty();
        if !comment.is_empty() { if !line.is_empty() { out.push(' ') } out.push_str(&comment_style(comment)) }
        out.push('\n');
    }
    Ok(out)
}
fn cont_dot(src: &str, line: &[Token], prev: &Token) -> bool {
    let ind = |at: usize| { let st = src[..at].rfind('\n').map_or(0, |x| x + 1); src[st..].len() - src[st..].trim_start().len() };
    !line.iter().any(|t| t.t == T::P("=>")) && ind(line[0].span.start as usize) > ind(prev.span.start as usize) || matches!(line[0].t, T::P("??"))
}
fn comment_style(c: &str) -> String { let n = c.bytes().take_while(|b| *b == b'/').count(); match c[n..].chars().next() { Some(x) if x.is_alphanumeric() => format!("{} {}", &c[..n], &c[n..]), _ => c.into() } }
fn value_end(t: &T) -> bool { matches!(t, T::Ident(_) | T::Upper(_) | T::Int(_) | T::Float(_) | T::Char(_) | T::Str(_) | T::P(")" | "]" | "}" | "?" | "!") | T::K("self" | "true" | "false" | "none" | "result")) }
fn space(l: &[Token], j: usize, src: &str) -> bool {
    let (a, b) = (&l[j - 1].t, &l[j].t);
    let gap = l[j].span.start > l[j - 1].span.end;
    let word = |t: &T| matches!(t, T::Ident(_) | T::Upper(_) | T::Int(_) | T::Float(_) | T::Char(_) | T::Str(_) | T::K(_));
    let _ = src;
    // Closure bars: an opening `|` follows something that cannot end a value.
    let bar = |k: usize| -> u8 { let mut open = false; let mut r = 0; for m in 0..=k { if l[m].t == T::P("|") { if open { open = false; r = 2 } else if m == 0 || !value_end(&l[m - 1].t) { open = true; r = 1 } else { r = 0 } } } r };
    let unary = |k: usize| matches!(l[k].t, T::P("-" | "~")) && (k == 0 || !value_end(&l[k - 1].t));
    match (a, b) {
        (_, T::P("," | ":" | ")" | "]" | "?" | "!")) => false,
        (T::P("("| "["), _) => false,
        (T::P("{"), T::P("}")) => false, (T::P("{"), _) | (_, T::P("}")) => true,
        (T::P("|"), T::P("|")) => false,
        (_, T::P("|")) => match bar(j) { 1 => !matches!(a, T::P("(")), 2 => false, _ => true },
        (T::P("|"), _) => bar(j - 1) != 1,
        (T::P("."), _) => false,
        (_, T::P(".")) => gap && !value_end(a) || matches!(a, T::P("," | "=" | "=>" | "|")) || matches!(a, T::K(k) if !matches!(*k, "self" | "result")),
        (T::P(".." | "..="), _) | (_, T::P(".." | "..=")) => false,
        (_, T::P("(")) => !(value_end(a) || matches!(a, T::K("fn"))) || matches!(a, T::K("result") if gap && false),
        (_, T::P("[")) => !value_end(a) || matches!(a, T::P("}")),
        (T::P("-" | "~"), _) if unary(j - 1) => false,
        (T::P("?" | "!"), _) => !matches!(b, T::P("." | "(" | "[")),
        (x, y) if word(x) && word(y) => true,
        _ => true,
    }
}
