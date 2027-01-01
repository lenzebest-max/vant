// Formatter and robustness checks. usage: node tests/robust.mjs VANT [count] [seed]
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from 'fs'; import { spawnSync, spawn } from 'child_process'; import path from 'path'
const root = path.resolve(import.meta.dirname, '..'), vant = path.resolve(process.argv[2]), count = +(process.argv[3] ?? 400); let seed = +(process.argv[4] ?? 1), bad = 0
const dir = path.join(root, 'tests/scratch/robust'); mkdirSync(dir, { recursive: true })
const files = ['std', 'tests/run', 'bench/vant', 'examples'].flatMap(d => { try { return readdirSync(path.join(root, d)).filter(f => f.endsWith('.vant')).map(f => path.join(root, d, f)) } catch { return [] } })
const fail = (...m) => { bad++; console.log(...m) }
// Formatting only moves white space, and formatting twice changes nothing.
for (const f of files) {
  const src = readFileSync(f, 'utf8'), t = path.join(dir, 'fmt.vant'); writeFileSync(t, src)
  const r = spawnSync(vant, ['fmt', t], { encoding: 'utf8' }); if (r.status !== 0) { fail('fmt failed', f, r.stderr); continue }
  const once = readFileSync(t, 'utf8'); spawnSync(vant, ['fmt', t]); const twice = readFileSync(t, 'utf8')
  if (once.replace(/\s/g, '') !== src.replace(/\s/g, '')) fail('fmt changed the text of', f)
  if (once !== twice) { const a = once.split('\n'), b = twice.split('\n'), i = a.findIndex((l, i) => l !== b[i]); fail('fmt is not stable', f, `line ${i + 1}\n${a[i]}\n${b[i]}`) }
}
// Damaged programs must give errors, never a crash or an endless loop.
const rnd = n => (seed = (seed * 48271) % 2147483647) % n, small = files.map(f => readFileSync(f, 'utf8')).filter(s => s.length < 9000)
const bits = ['{', '}', '(', ')', '[', ']', '"', "'", '\\', '=>', '..', '?', '!', ' mut ', ' own ', ' view ', 'match ', 'if ', 'fn ', '\n', ' -> ', ': ', ', ', '0', '"{', '9999999999999999999999', 'self', '.', '|', '+%', 'é']
const damage = s => { for (let k = 1 + rnd(4); k--;) { const a = rnd(s.length), b = Math.min(s.length, a + rnd(30)); const how = rnd(4); s = how === 0 ? s.slice(0, a) + s.slice(b) : how === 1 ? s.slice(0, a) + bits[rnd(bits.length)] + s.slice(a) : how === 2 ? s.slice(0, a) + s.slice(a, b) + s.slice(a) : s.slice(0, a) + s.slice(rnd(s.length)).slice(0, 40) + s.slice(b) } return s }
let n = 0
const worker = async id => { while (n < count) { const i = n++, f = path.join(dir, `f${id}.vant`), src = damage(small[rnd(small.length)]); writeFileSync(f, src)
  const code = await new Promise(ok => { const p = spawn(vant, ['check', f, '--json'], { stdio: ['ignore', 'ignore', 'pipe'] }); let e = ''; p.stderr.on('data', d => e += d); const t = setTimeout(() => p.kill(), 10000); p.on('close', c => { clearTimeout(t); ok(c === 0 || c === 1 ? '' : `exit ${c} ${e.slice(0, 300)}`) }) })
  if (code) { const keep = path.join(dir, `crash${i}.vant`); writeFileSync(keep, src); fail(keep, code) } } }
await Promise.all([0, 1, 2, 3].map(worker))
console.log(`${files.length} files formatted, ${count} damaged programs, ${bad} problems`); process.exit(bad ? 1 : 0)
