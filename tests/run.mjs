// Runs every program in tests/run and tests/fail. Usage: node tests/run.mjs [--vant path] [--dev] [filter]
import { readdirSync, readFileSync, mkdirSync } from 'fs'
import { execFile } from 'child_process'
import path from 'path'
const root = path.resolve(import.meta.dirname, '..')
const a = process.argv.slice(2); const opt = (n, d) => { const i = a.indexOf(n); if (i < 0) return d; return a.splice(i, 2)[1] }
const vant = path.resolve(opt('--vant', path.join(root, 'target/release/vant.exe'))), jobs = +opt('--jobs', 4), profile = opt('--profile', 'release')
const filter = a[0] ?? ''
const list = d => readdirSync(path.join(root, 'tests', d)).filter(f => f.endsWith('.vant') && f.includes(filter)).map(f => path.join(root, 'tests', d, f))
const run = args => new Promise(r => execFile(vant, args, { encoding: 'utf8', timeout: 60000, maxBuffer: 1 << 26 }, (e, out, err) => r({ code: e ? e.code ?? 1 : 0, out: out.replace(/\r/g, ''), err })))
let pass = 0, bad = []
const tasks = [
  ...list('run').map(f => async () => {
    const src = readFileSync(f, 'utf8'), want = src.split('\n').filter(l => l.startsWith('//= ') || l === '//=').map(l => l.slice(4)).join('\n')
    const code = +(src.match(/^\/\/exit (\d+)/m)?.[1] ?? 0), er = src.match(/^\/\/stderr (.*)/m)?.[1]
    const r = await run(['run', f, `--profile=${profile}`]); const got = r.out.replace(/\n$/, '')
    if (!got && r.code) return `${path.basename(f)}: exit ${r.code}\n${r.err.slice(0, 1800)}`
    if (got !== want || r.code !== code || er && !r.err.includes(er)) return `${path.basename(f)}: exit ${r.code}\n${diff(want, got)}${r.err.slice(0, 1500)}`
  }),
  ...list('fail').map(f => async () => {
    const want = [...readFileSync(f, 'utf8').split('\n').entries()].flatMap(([i, l]) => [...l.matchAll(/\/\/! (\w\d+)/g)].map(m => `${m[1]}:${i + 1}`)).sort().join(' ')
    const r = await run(['check', f, '--json']); let got
    try { got = JSON.parse(r.out).diagnostics.map(d => `${d.code}:${d.line}`).sort().join(' ') } catch { got = r.out + r.err }
    if (got !== want) return `${path.basename(f)}:\n  want ${want}\n  got  ${got}`
  })]
const diff = (w, g) => { const x = w.split('\n'), y = g.split('\n'); let o = ''; for (let i = 0; i < Math.max(x.length, y.length); i++) if (x[i] !== y[i]) { o += `  line ${i + 1}\n    want ${x[i]}\n    got  ${y[i]}\n`; if (o.length > 900) break } return o }
await Promise.all(Array.from({ length: jobs }, async () => { while (tasks.length) { const e = await tasks.shift()(); if (e) bad.push(e); else pass++ } }))
for (const b of bad) console.log(b)
console.log(`${pass} passed, ${bad.length} failed`); process.exit(bad.length ? 1 : 0)
