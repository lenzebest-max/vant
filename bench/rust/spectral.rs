fn a(i: usize, j: usize) -> f64 { 1.0 / ((i + j) * (i + j + 1) / 2 + i + 1) as f64 }
fn times(v: &[f64], out: &mut [f64]) {
    for (i, x) in out.iter_mut().enumerate() { let mut s = 0.0; for (j, y) in v.iter().enumerate() { s += a(i, j) * y } *x = s }
}
fn transposed(v: &[f64], out: &mut [f64]) {
    for (i, x) in out.iter_mut().enumerate() { let mut s = 0.0; for (j, y) in v.iter().enumerate() { s += a(j, i) * y } *x = s }
}
fn main() {
    let n = 2000;
    let (mut u, mut v, mut t) = (vec![1.0; n], vec![0.0; n], vec![0.0; n]);
    for _ in 0..10 { times(&u, &mut t); transposed(&t, &mut v); times(&v, &mut t); transposed(&t, &mut u); }
    let (mut uv, mut vv) = (0.0, 0.0);
    for i in 0..n { uv += u[i] * v[i]; vv += v[i] * v[i]; }
    println!("{:.9}", f64::sqrt(uv / vv));
}
