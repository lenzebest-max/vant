use std::{collections::HashMap, fmt::Write};
fn main() {
    let mut text = String::new();
    let mut x: i64 = 1;
    for i in 0..3000000 {
        x = (x * 1103515245 + 12345) % 2147483648;
        write!(text, "w{}", x / 65536 % 50000).unwrap();
        text.push_str(if i % 12 == 11 { "\n" } else { " " });
    }
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for w in text.split_whitespace() { *counts.entry(w).or_default() += 1; }
    let mut top: Vec<_> = counts.iter().collect();
    top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    println!("{}", counts.len());
    for (w, n) in &top[..10] { println!("{w} {n}"); }
}
