// Talks to `vant mcp` and `vant lsp` the way a client does. usage: node tests/servers.mjs VANT
import { spawn } from 'child_process'; import { mkdirSync, writeFileSync } from 'fs'; import path from 'path'; import { pathToFileURL } from 'url'
const root = path.resolve(import.meta.dirname, '..'), vant = path.resolve(process.argv[2] ?? path.join(root, 'target/release/vant' + (process.platform === 'win32' ? '.exe' : '')))
const dir = path.join(root, 'tests/scratch/servers'); mkdirSync(dir, { recursive: true })
const good = 'fn double(n: int) -> int = n * 2\n\nfn main() {\n    print(double(4))\n}\n\ntest "double" { assert double(2) == 4 }\n', broken = 'fn main() {\n    let n = 1\n    n += 1\n    print(n)\n}\n'
writeFileSync(path.join(dir, 'good.vant'), good); writeFileSync(path.join(dir, 'broken.vant'), broken)
let bad = 0, count = 0
const expect = (name, ok, got) => { count++; if (!ok) { bad++; console.log(`FAIL ${name}\n     ${JSON.stringify(got)?.slice(0, 600)}`) } }

function client(args, framed) {
  const p = spawn(vant, args, { cwd: dir, stdio: ['pipe', 'pipe', 'inherit'] }), waiting = new Map(), notes = []; let buf = Buffer.alloc(0), id = 0
  const got = m => { if (m.id !== undefined && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id) } else notes.push(m) }
  p.stdout.on('data', d => {
    buf = Buffer.concat([buf, d])
    for (;;) {
      if (framed) { const h = buf.indexOf('\r\n\r\n'); if (h < 0) return; const n = +/content-length: *(\d+)/i.exec(buf.subarray(0, h).toString())[1]; if (buf.length < h + 4 + n) return; got(JSON.parse(buf.subarray(h + 4, h + 4 + n).toString())); buf = buf.subarray(h + 4 + n) }
      else { const n = buf.indexOf(10); if (n < 0) return; const line = buf.subarray(0, n).toString().trim(); buf = buf.subarray(n + 1); if (line) got(JSON.parse(line)) }
    }
  })
  const send = m => { const s = JSON.stringify({ jsonrpc: '2.0', ...m }); p.stdin.write(framed ? `Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}` : s + '\n') }
  return {
    notes, p, tell: (method, params) => send({ method, params }),
    ask: (method, params) => new Promise(done => { const n = ++id; const t = setTimeout(() => { waiting.delete(n); done({ error: 'no answer after 8 seconds' }) }, 8000); waiting.set(n, m => { clearTimeout(t); done(m) }); send({ id: n, method, params }) }),
  }
}

async function mcp() {
  const c = client(['mcp'], false)
  const hi = await c.ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } })
  expect('mcp initialize', hi.result?.serverInfo?.name, hi); c.tell('notifications/initialized', {})
  const tools = (await c.ask('tools/list', {})).result?.tools ?? []
  expect('mcp tools', tools.length >= 10 && tools.every(t => t.name && t.description && t.inputSchema?.type === 'object'), tools.map(t => t.name))
  const call = async (name, args) => { const r = await c.ask('tools/call', { name, arguments: args }); return r.result?.content?.[0]?.text ?? JSON.stringify(r) }
  const samples = { check: { file: 'broken.vant' }, outline: { file: 'good.vant' }, symbol: { file: 'good.vant', name: 'double' }, context: { file: 'good.vant', name: 'double' }, impact: { file: 'good.vant', name: 'double' }, test: { file: 'good.vant' }, std: { module: 'std.fs' }, explain: { code: 'E0303' } }
  const want = { check: 'E0303', outline: 'double', symbol: 'double', context: 'n * 2', impact: 'main', test: '', std: 'read', explain: 'immutable' }
  for (const k in samples) { const t = await call(k, samples[k]); expect('mcp ' + k, t.includes(want[k]) && !/unknown tool|no vant.toml/.test(t), { schema: tools.find(t => t.name === k)?.inputSchema?.properties, answer: t }) }
  const none = await c.ask('tools/call', { name: 'nothing', arguments: {} }); expect('mcp unknown tool is refused', none.error || none.result?.isError, none)
  c.p.stdin.end()
}

async function lsp() {
  const c = client(['lsp'], true), uri = f => pathToFileURL(path.join(dir, f)).href
  const hi = await c.ask('initialize', { processId: null, rootUri: pathToFileURL(dir).href, capabilities: {} })
  const can = hi.result?.capabilities; expect('lsp initialize', can, hi); c.tell('initialized', {})
  for (const [f, text] of [['broken.vant', broken], ['good.vant', good]]) c.tell('textDocument/didOpen', { textDocument: { uri: uri(f), languageId: 'vant', version: 1, text } })
  const at = (f, line, character) => ({ textDocument: { uri: uri(f) }, position: { line, character } })
  const hover = await c.ask('textDocument/hover', at('good.vant', 3, 12)); expect('lsp hover', JSON.stringify(hover.result ?? '').includes('double'), hover)
  const def = await c.ask('textDocument/definition', at('good.vant', 3, 12)); expect('lsp definition', JSON.stringify(def.result ?? '').includes('"line":0'), def)
  if (can?.documentFormattingProvider) { const f = await c.ask('textDocument/formatting', { textDocument: { uri: uri('good.vant') }, options: { tabSize: 4, insertSpaces: true } }); expect('lsp formatting', Array.isArray(f.result), f) }
  if (can?.completionProvider) { const r = await c.ask('textDocument/completion', at('good.vant', 3, 10)); expect('lsp completion', (r.result?.items ?? r.result)?.length, r) }
  const d = c.notes.filter(n => n.method === 'textDocument/publishDiagnostics'); expect('lsp diagnostics', d.some(n => n.params.uri.endsWith('broken.vant') && n.params.diagnostics[0]?.code === 'E0303'), d)
  const bye = await c.ask('shutdown', null); expect('lsp shutdown', 'result' in bye, bye); c.tell('exit'); c.p.stdin.end()
}
await Promise.all([mcp(), lsp()])
console.log(`${count - bad} of ${count} server checks passed`); process.exit(bad ? 1 : 0)
