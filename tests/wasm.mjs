// Runs tests/run programs as WebAssembly under node.
import { readdirSync, readFileSync } from 'fs'; import { execFileSync } from 'child_process'; import path from 'path'
const root = path.resolve(import.meta.dirname, '..'), vant = path.resolve(process.argv[2] ?? path.join(root, 'target/release/vant' + (process.platform === 'win32' ? '.exe' : ''))); let bad = 0, n = 0
for (const p of ['tests/run', 'site/samples'].flatMap(d => readdirSync(path.join(root, d)).map(f => path.join(root, d, f))).filter(f => f.endsWith('.vant') && f.includes(process.argv[3] ?? ''))) {
  const f = path.basename(p), src = readFileSync(p, 'utf8'); if (src.includes('//native') || src.includes('//exit') || !src.includes('//=') && !process.argv[3]) continue
  const out = path.join(root, 'tests/scratch/out', f + '.wasm'); let got = '', err = ''
  try {
    execFileSync(vant, ['build', p, '--target', 'wasm', '-o', out], { stdio: 'pipe' })
    const mem = () => inst.exports.memory.buffer
    const env = { env_write: (s, a, c) => { const t = Buffer.from(new Uint8Array(mem(), Number(a), Number(c))).toString(); if (s === 1n) got += t; else err += t }, env_now: () => performance.now(), env_wall: () => Date.now(), env_exit: c => { throw new Error('exit ' + c) }, fmod: (a, b) => a % b }
    for (const k of ['sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'atan2', 'exp', 'log', 'log2', 'log10', 'pow']) env[k] = Math[k]
    const inst = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(out)), { env })
    inst.exports._start()
  } catch (e) { if (!String(e).includes('exit 0')) err += String(e.stderr ?? '') + e }
  const want = src.split('\n').filter(l => l.startsWith('//= ') || l === '//=').map(l => l.slice(4)).join('\n'); n++
  if (got.replace(/\n$/, '') !== want) { bad++; const x = want.split('\n'), y = got.split('\n'), i = x.findIndex((l, i) => l !== y[i]); console.log(`${f}: line ${i + 1}\n  want ${x[i]}\n  got  ${y[i]}\n${err.slice(0, 900)}`) }
}
console.log(`${n - bad} passed, ${bad} failed (wasm)`); process.exit(bad ? 1 : 0)
