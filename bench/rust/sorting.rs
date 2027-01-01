fn main() {
    let mut x: i64 = 12345;
    let mut xs = Vec::new();
    for _ in 0..5000000 { x = (x * 48271 + 11) % 2147483647; xs.push(x); }
    xs.sort_unstable();
    let mut h = 0;
    for (i, v) in xs.iter().enumerate() { if i % 500000 == 0 { h = (h * 31 + v) % 1000000007 } }
    println!("{h}");
}
