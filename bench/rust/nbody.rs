struct Body { x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, mass: f64 }
const PI: f64 = 3.141592653589793;
const SUN: f64 = 4.0 * PI * PI;
const YEAR: f64 = 365.24;

fn energy(bodies: &[Body]) -> f64 {
    let mut e = 0.0;
    for (i, b) in bodies.iter().enumerate() {
        e += 0.5 * b.mass * (b.vx * b.vx + b.vy * b.vy + b.vz * b.vz);
        for c in &bodies[i + 1..] {
            let (dx, dy, dz) = (b.x - c.x, b.y - c.y, b.z - c.z);
            e -= b.mass * c.mass / (dx * dx + dy * dy + dz * dz).sqrt();
        }
    }
    e
}
fn advance(bodies: &mut [Body], dt: f64) {
    for i in 0..bodies.len() {
        let (l, r) = bodies.split_at_mut(i + 1);
        let a = &mut l[i];
        for b in r {
            let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
            let d2 = dx * dx + dy * dy + dz * dz;
            let mag = dt / (d2 * d2.sqrt());
            let mi = a.mass * mag;
            let mj = b.mass * mag;
            a.vx -= dx * mj; a.vy -= dy * mj; a.vz -= dz * mj;
            b.vx += dx * mi; b.vy += dy * mi; b.vz += dz * mi;
        }
    }
    for b in bodies { b.x += dt * b.vx; b.y += dt * b.vy; b.z += dt * b.vz; }
}
fn main() {
    let b = |x, y, z, vx: f64, vy: f64, vz: f64, m: f64| Body { x, y, z, vx: vx * YEAR, vy: vy * YEAR, vz: vz * YEAR, mass: m * SUN };
    let mut bodies = vec![
        b(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0),
        b(4.84143144246472090, -1.16032004402742839, -0.103622044471123109, 0.00166007664274403694, 0.00769901118419740425, -0.0000690460016972063023, 0.000954791938424326609),
        b(8.34336671824457987, 4.12479856412430479, -0.403523417114321381, -0.00276742510726862411, 0.00499852801234917238, 0.0000230417297573763929, 0.000285885980666130812),
        b(12.8943695621391310, -15.1111514016986312, -0.223307578892655734, 0.00296460137564761618, 0.00237847173959480950, -0.0000296589568540237556, 0.0000436624404335156298),
        b(15.3796971148509165, -25.9193146099879641, 0.179258772950371181, 0.00268067772490389322, 0.00162824170038242295, -0.0000951592254519715870, 0.0000515138902046611451),
    ];
    let (mut px, mut py, mut pz) = (0.0, 0.0, 0.0);
    for b in &bodies { px += b.vx * b.mass; py += b.vy * b.mass; pz += b.vz * b.mass; }
    bodies[0].vx = -px / SUN; bodies[0].vy = -py / SUN; bodies[0].vz = -pz / SUN;
    println!("{:.9}", energy(&bodies));
    for _ in 0..5000000 { advance(&mut bodies, 0.01) }
    println!("{:.9}", energy(&bodies));
}
