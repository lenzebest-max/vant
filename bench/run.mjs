// Builds and times every benchmark. usage: node bench/run.mjs [--vant PATH] [--runs N] [filter]
import { execFileSync, spawnSync } from 'child_process'; import { mkdirSync, statSync, readdirSync, writeFileSync, existsSync } from 'fs'; import path from 'path'; import os from 'os'
const arg = (n, d) => { const i = process.argv.indexOf(n); return i < 0 ? d : process.argv.splice(i, 2)[1] }
const here = import.meta.dirname, vant = path.resolve(arg('--vant', path.join(here, '../target/release/vant.exe'))), runs = +arg('--runs', 11), note = arg('--note', ''), out = path.join(here, '../tests/scratch/bench'); mkdirSync(out, { recursive: true })
process.on('uncaughtException', e => { console.error(String(e.stderr?.length ? e.stderr : e.message).slice(0, 2000)); process.exit(1) })
const filter = process.argv[2] ?? '', E = { stdio: 'pipe' }
const langs = {
  vant: [s => path.join(here, 'vant', s + '.vant'), (s, o) => execFileSync(vant, ['build', s, '-o', o], E)],
  rust: [s => path.join(here, 'rust', s + '.rs'), (s, o) => execFileSync('rustc', ['--edition', '2024', '-C', 'opt-level=3', '-C', 'target-cpu=x86-64-v2', '-C', 'codegen-units=1', '-C', 'lto=fat', '-C', 'panic=abort', '-C', 'strip=symbols', s, '-o', o], E)],
  c: [s => path.join(here, 'c', s + '.c'), (s, o) => execFileSync('gcc', ['-O3', '-march=x86-64-v2', '-flto', '-s', s, '-o', o, '-lm'], E)],
}
// Peak memory comes from a small program that waits for the benchmark and asks Windows.
const peak = path.join(out, 'peak.exe'); execFileSync(vant, ['build', path.join(here, 'peak.vant'), '-o', peak], E)
const med = v => [...v].sort((a, b) => a - b)[v.length >> 1], res = {}
for (const name of readdirSync(path.join(here, 'vant')).map(f => f.replace('.vant', '')).filter(f => f.includes(filter))) {
  const row = {}; let want
  for (const [l, [src, build]] of Object.entries(langs)) {
    if (!existsSync(src(name))) continue
    const exe = path.join(out, `${name}-${l}.exe`), c = []
    for (let i = 0; i < 3; i++) { const t = performance.now(); build(src(name), exe); c.push(performance.now() - t) }
    const text = spawnSync(exe, { encoding: 'utf8' }).stdout.replace(/\r/g, ''); want ??= text
    if (text !== want) throw new Error(`${name}: ${l} prints something else:\n${text}\n${want}`)
    row[l] = { exe, build_ms: +med(c).toFixed(1), bytes: statSync(exe).size, t: [] }
  }
  // Take turns, so that changes in clock speed affect every language.
  for (let i = 0; i < (name === 'hello' ? runs * 4 : runs); i++) for (const r of Object.values(row)) { const [ns, mem] = execFileSync(peak, [r.exe], { encoding: 'utf8' }).split(' ').map(Number); r.t.push(ns / 1e6); r.peak = Math.max(r.peak ?? 0, mem) }
  for (const r of Object.values(row)) { r.ms = +med(r.t).toFixed(3); r.min_ms = +Math.min(...r.t).toFixed(3); r.max_ms = +Math.max(...r.t).toFixed(3); r.all_ms = r.t.map(x => +x.toFixed(3)); r.peak_kb = Math.round(r.peak / 1024); delete r.t; delete r.peak; delete r.exe }
  // The edit-and-run cycle: a full build without optimization.
  const quick = { vant: o => [vant, ['build', path.join(here, 'vant', name + '.vant'), '--dev', '-o', o]], rust: o => ['rustc', ['--edition', '2024', path.join(here, 'rust', name + '.rs'), '-o', o]], c: o => ['gcc', ['-O0', path.join(here, 'c', name + '.c'), '-o', o, '-lm']] }
  for (const [l, r] of Object.entries(row)) { const c = []; for (let i = 0; i < 3; i++) { const [p, a] = quick[l](path.join(out, `quick-${l}.exe`)); const t = performance.now(); execFileSync(p, a, E); c.push(performance.now() - t) } r.dev_build_ms = +med(c).toFixed(1) }
  res[name] = row
  console.log(name.padEnd(11), Object.entries(row).map(([l, r]) => `${l} ${r.ms} ms, ${r.peak_kb} KB, exe ${(r.bytes / 1024).toFixed(1)} KB, build ${r.build_ms} ms`).join(' | '))
}
const v = (c, a) => execFileSync(c, a, { encoding: 'utf8' }).split('\n')[0].trim()
if (!filter) writeFileSync(path.join(here, 'results.json'), JSON.stringify({ date: new Date().toISOString().slice(0, 10), cpu: os.cpus()[0].model.trim(), memory_gb: Math.round(os.totalmem() / 2 ** 30), os: os.version() + ' ' + os.release(), runs, note, tools: { vant: v(vant, ['version']), rust: v('rustc', ['--version']), c: v('gcc', ['--version']) }, flags: { vant: 'build (release profile: LLVM -O3, x86-64-v2)', rust: '-C opt-level=3 -C target-cpu=x86-64-v2 -C codegen-units=1 -C lto=fat -C panic=abort -C strip=symbols', c: '-O3 -march=x86-64-v2 -flto -s' }, results: res }, null, 1))
