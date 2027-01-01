fn main() {
    let n = 1000;
    let mut total = 0;
    for y in 0..n { for x in 0..n {
        let (cr, ci) = (2.0 * x as f64 / n as f64 - 1.5, 2.0 * y as f64 / n as f64 - 1.0);
        let (mut r, mut i, mut k) = (0.0, 0.0, 0);
        while k < 200 && r * r + i * i <= 4.0 { (r, i) = (r * r - i * i + cr, 2.0 * r * i + ci); k += 1 }
        total += k;
    } }
    println!("{total}");
}
