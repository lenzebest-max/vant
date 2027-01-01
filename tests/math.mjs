// Compares std/os_math.vant with the mathematical functions of Windows. usage: node tests/math.mjs VANT [count]
import { readFileSync, writeFileSync, mkdirSync } from 'fs'; import { spawnSync } from 'child_process'; import path from 'path'
const root = path.resolve(import.meta.dirname, '..'), vant = path.resolve(process.argv[2] ?? path.join(root, 'target/release/vant' + (process.platform === 'win32' ? '.exe' : ''))), count = +(process.argv[3] ?? 200000), dir = path.join(root, 'tests/scratch/math'); mkdirSync(dir, { recursive: true })
// The library's own built-ins (`__bits` and others) only exist inside the library, so the copy spells them out.
const own = { __bits: 'bits_of', __from_bits: 'f64.from_bits', __fabs: 'abs_of', __floor: 'floor_of', __sqrt: 'root_of', __clz: 'zeros', __mulhi: 'high_half', __ult: 'below' }
let lib = readFileSync(path.join(root, 'std/os_math.vant'), 'utf8').replace(/\r/g, '').replace(/^static os_two_over_pi/m, 'const os_two_over_pi').replace(/\bos_/g, 'my_')
for (const k in own) lib = lib.replaceAll(k + '(', own[k] + '(')
const one = ['sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'exp', 'log', 'log2', 'log10'], two = ['pow', 'atan2', 'fmod']
const theirs = { log: 'x.ln()', pow: 'x.pow(y)', atan2: 'x.atan2(y)', fmod: 'x % y' }
const special = ['0.0', '-1.0 * 0.0', '1.0', '-1.0', '0.5', '2.0', '-2.0', '3.0', '-3.0', '1e300', '-1e300', '1e-310', '4.0', '10.0', '1000.0', 'f64.infinity', '0.0 - f64.infinity', 'f64.nan', '709.7', '-745.0', '1e22', '3.141592653589793', '1.5707963267948966', '9007199254740993.0', '0.1']
writeFileSync(path.join(dir, 'math.vant'), `import std.random
${lib}
fn bits_of(x: f64) -> int = x.bits()
fn abs_of(x: f64) -> f64 = x.abs()
fn floor_of(x: f64) -> f64 = x.floor()
fn root_of(x: f64) -> f64 = x.sqrt()
fn zeros(x: int) -> int {
    for i in 0..64 { if x << i < 0 { return i } }
    64
}
fn below(a: int, b: int) -> bool = a as u64 < b as u64
fn high_half(a: u64, b: u64) -> u64 {
    let (al, ah, bl, bh) = (a & 0xFFFFFFFF, a >> 32, b & 0xFFFFFFFF, b >> 32)
    let (ll, lh, hl) = (al * bl, al * bh, ah * bl)
    let mid = (ll >> 32) + (lh & 0xFFFFFFFF) + (hl & 0xFFFFFFFF)
    ah * bh + (lh >> 32) + (hl >> 32) + (mid >> 32)
}
fn place(x: f64) -> int = if x.bits() < 0 { 0 - (x.bits() << 1 >> 1 & 0x7FFFFFFFFFFFFFFF) } else { x.bits() }
struct Score {
    name: str
    worst: int = 0
    x: f64 = 0.0
    y: f64 = 0.0
    off: int = 0
}
impl Score {
    fn add(mut self, got: f64, want: f64, x: f64, y: f64) {
        if got == want and (got != 0.0 or got.bits() == want.bits()) or got != got and want != want { return }
        // The distance in steps between neighbouring numbers.
        let d = if got == 0.0 and want == 0.0 { 1000000 } else if got != got or want != want or got.is_finite() != want.is_finite() { 1 << 40 } else { (place(got) -% place(want)).abs() }
        self.off += 1
        if d > self.worst {
            self.worst = d
            self.x = x
            self.y = y
        }
    }
}
fn pick(mut r: random.Rng) -> f64 {
    match r.next_int() & 7 {
        0 => f64.from_bits(r.next_int())
        1 => (r.next_int() % 1000) as f64 * 0.5
        2 => (r.next_int() % 2000) as f64 * 1.5707963267948966
        3 => (r.next_int() % 1000000) as f64 * 1e-6
        4 => 1.0 + (r.next_int() % 1000000) as f64 * 1e-9
        5 => (r.next_int() % 1000000000) as f64 * 1e6
        _ => (r.next_int() % 1000000000000) as f64 * 1e-10
    }
}
fn main() {
    var r = random.seeded(${process.argv[4] ?? 1})
    let special = [${special.join(', ')}]
    var s = [${[...one, ...two].map(n => `Score("${n}")`).join(', ')}]
    for i in 0..${count} + special.len * special.len {
        let k = i - ${count}
        let x = if k >= 0 { special[k / special.len] } else { pick(mut r) }
        let y = if k >= 0 { special[k % special.len] } else { pick(mut r) }
${[...one.map((n, i) => `        s[${i}].add(my_${n}(x), ${theirs[n] ?? `x.${n}()`}, x, 0.0)`), ...two.map((n, i) => `        s[${i + one.length}].add(my_${n}(x, y), ${theirs[n]}, x, y)`)].join('\n')}
    }
    for x in s { print("{x.name:<6} worst {x.worst:>14}  different {x.off:>7}  at {x.x} {x.y}") }
}
`)
const r = spawnSync(vant, ['run', path.join(dir, 'math.vant'), '--release'], { encoding: 'utf8' }); process.stdout.write(r.stdout + r.stderr)
const bad = r.status !== 0 || r.stdout.trim().split('\n').some(l => +l.match(/worst +(\d+)/)[1] > 4)
console.log(bad ? 'FAIL: more than 4 steps away from the system library' : `all within 4 steps of the system library on ${count} random inputs and special values`); process.exit(bad ? 1 : 0)
