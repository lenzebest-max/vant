// Compiles every `vant` code block of the documentation. usage: node tests/docs.mjs VANT
import { readFileSync, readdirSync, writeFileSync, mkdirSync } from 'fs'; import { spawnSync } from 'child_process'; import path from 'path'
const root = path.resolve(import.meta.dirname, '..'), vant = path.resolve(process.argv[2] ?? path.join(root, 'target/release/vant' + (process.platform === 'win32' ? '.exe' : ''))), dir = path.join(root, 'tests/scratch/docs'); mkdirSync(dir, { recursive: true })
let n = 0, bad = 0
for (const f of ['README.md', 'VANT_AGENT_GUIDE.md', ...readdirSync(path.join(root, 'docs')).map(f => 'docs/' + f)].filter(f => f.endsWith('.md'))) {
  let text; try { text = readFileSync(path.join(root, f), 'utf8').replace(/\r/g, '') } catch { continue }
  for (const m of text.matchAll(/^```vant\n([\s\S]*?)^```/gm)) {
    n++; const p = path.join(dir, `block${n}.vant`); writeFileSync(p, m[1])
    for (const a of [['check', p], ...(m[1].includes('\ntest ') || !m[1].includes('fn main') ? [['test', p]] : [])]) { const r = spawnSync(vant, a, { encoding: 'utf8' }); if (r.status !== 0) { bad++; console.log(`${f}, line ${text.slice(0, m.index).split('\n').length}:\n${r.stdout}${r.stderr}`); break } }
  }
}
console.log(`${n - bad} of ${n} documentation samples compile`); process.exit(bad ? 1 : 0)
