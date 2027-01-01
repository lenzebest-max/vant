fn main() {
    let n = 10;
    let mut p: Vec<usize> = (0..n).collect();
    let mut q = vec![0; n];
    let mut s: Vec<usize> = (0..n).collect();
    let (mut sign, mut most, mut sum) = (1i64, 0i64, 0i64);
    loop {
        if p[0] != 0 {
            q.copy_from_slice(&p);
            let mut flips = 1;
            loop {
                let first = q[0];
                let next = q[first];
                if next == 0 { break }
                q[first] = first;
                if first >= 3 { q[1..first].reverse() }
                q[0] = next;
                flips += 1;
            }
            sum += sign * flips;
            most = most.max(flips);
        }
        if sign == 1 { p.swap(0, 1); sign = -1 } else {
            p.swap(1, 2);
            sign = 1;
            for i in 2..n {
                let k = s[i];
                if k != 0 { s[i] = k - 1; break }
                if i == n - 1 { println!("{sum}\nPfannkuchen({n}) = {most}"); return }
                s[i] = i;
                p[..i + 2].rotate_left(1);
            }
        }
    }
}
