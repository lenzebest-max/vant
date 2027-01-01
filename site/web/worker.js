// The Vant compiler and the programs it makes run here, away from the page.
const compiler = WebAssembly.instantiateStreaming(fetch('playground.wasm'), {}).then(r => r.instance.exports)
let out = ''
const MOST = 200000
function call(c, name, source) {
  const t = new TextEncoder().encode(source), p = c.input(t.length)
  new Uint8Array(c.memory.buffer, p, t.length).set(t)
  const n = c[name](p, t.length)
  const r = new Uint8Array(c.memory.buffer, c.result(), n).slice()
  return [r[0], r.subarray(1)]
}
onmessage = async ({ data: { kind, source } }) => {
  const c = await compiler, text = b => new TextDecoder().decode(b)
  out = ''
  if (kind === 'format') { const [ok, b] = call(c, 'format', source); return postMessage({ kind: ok ? 'ok' : 'bad', text: text(b) }) }
  const t = performance.now(), [ok, b] = call(c, 'compile', source), ms = performance.now() - t
  if (!ok) return postMessage({ kind: 'bad', text: text(b) })
  postMessage({ kind: 'started' })
  let memory
  const env = {
    env_write: (s, at, n) => { out += text(new Uint8Array(memory.buffer, Number(at), Number(n))); if (out.length > MOST) throw Error('The program printed too much.') },
    env_now: () => performance.now(), env_wall: () => Date.now(), env_exit: code => { throw Object.assign(Error('exit'), { code: Number(code) }) }, fmod: (a, b) => a % b,
  }
  for (const k of ['sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'atan2', 'exp', 'log', 'log2', 'log10', 'pow']) env[k] = Math[k]
  let bad = false
  try { const i = (await WebAssembly.instantiate(b, { env })).instance; memory = i.exports.memory; i.exports._start() }
  catch (e) { if (e.code !== 0) { bad = true; if (e.code === undefined) out += e.message === 'unreachable' ? '' : e instanceof RangeError ? 'The program used too much stack.' : e.message } }
  postMessage({ kind: bad ? 'bad' : 'ok', text: out, ms, bytes: b.length })
}
