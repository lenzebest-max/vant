fn main() {
    let n = 700;
    let (mut a, mut b, mut c) = (vec![0.0; n * n], vec![0.0; n * n], vec![0.0; n * n]);
    for i in 0..n * n { a[i] = (i % 97) as f64 * 0.5; b[i] = (i % 89) as f64 * 0.25; }
    for i in 0..n { for k in 0..n {
        let x = a[i * n + k];
        for (c, b) in c[i * n..][..n].iter_mut().zip(&b[k * n..][..n]) { *c += x * b }
    } }
    let mut trace = 0.0;
    for i in 0..n { trace += c[i * n + i] }
    println!("{trace:.3}");
}
