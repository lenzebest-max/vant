// Connects the WebAssembly parts of the page to the browser. The flags and the
// code colours are in page.wasm, the compiler is in playground.wasm (see worker.js).
const $ = (s, e = document) => e.querySelector(s), $$ = (s, e = document) => [...e.querySelectorAll(s)]
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
document.documentElement.style.setProperty('--sb', innerWidth - document.documentElement.clientWidth + 'px')

const env = { env_write() {}, env_now: () => performance.now(), env_wall: () => Date.now(), env_exit: c => { throw Error('exit ' + c) }, fmod: (a, b) => a % b }
for (const k of ['sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'atan2', 'exp', 'log', 'log2', 'log10', 'pow']) env[k] = Math[k]
let vant
const ready = WebAssembly.instantiateStreaming(fetch('page.wasm'), { env }).then(r => { vant = r.instance.exports }).catch(() => {})

// ---- flags ----
const scenes = []
function scene(canvas, layout) {
  const s = { canvas, layout, id: vant.scene(1n, 1n), seen: false, ctx: canvas.getContext('2d') }
  s.fit = () => {
    const d = Math.min(devicePixelRatio || 1, 1.5), w = Math.round(canvas.clientWidth * d), h = Math.round(canvas.clientHeight * d)
    if (!w || !h) return
    canvas.width = s.w = w; canvas.height = s.h = h; s.d = d
    vant.resize(s.id, BigInt(w), BigInt(h))
    for (const [letter, x, y, fw, fh] of layout(w / d, h / d)) vant.hang(s.id, BigInt(letter.charCodeAt(0)), x * d, y * d, fw * d, fh * d)
    draw(s, 90)
  }
  new ResizeObserver(s.fit).observe(canvas)
  new IntersectionObserver(e => { s.seen = e[0].isIntersecting }).observe(canvas)
  scenes.push(s)
  return s
}
function draw(s, steps) {
  const at = Number(vant.frame(s.id, BigInt(steps)))
  s.ctx.putImageData(new ImageData(new Uint8ClampedArray(vant.memory.buffer, at, s.w * s.h * 4), s.w, s.h), 0, 0)
}
let last = 0, owed = 0
function tick(now) {
  // The cloth moves in steps of 1/60 second, whatever the screen's refresh rate is.
  owed = Math.min(owed + (now - last) / 16.667, 3); last = now
  const steps = Math.floor(owed); owed -= steps
  if (steps) for (const s of scenes) if (s.seen && s.w) draw(s, steps)
  requestAnimationFrame(tick)
}
ready.then(() => {
  if (!vant) return
  const word = $('#word')
  if (word) {
    const main = scene($('#hoist'), (w, h) => {
      const t = [...(word.value.toLowerCase().replace(/[^a-z]/g, '') || 'vant')], top = h > 500 ? 20 : 8
      const fh = Math.min((h - top * 2) / (t.length + (t.length - 1) * .14), w * .8 / 1.5, 190)
      return t.map((c, i) => [c, 0, top + i * fh * 1.14, fh * 1.5, fh])
    })
    word.addEventListener('input', () => { main.fit(); main.canvas.setAttribute('aria-label', `Signal flags that spell ${word.value}.`) })
    word.form.addEventListener('submit', e => e.preventDefault())
    main.canvas.addEventListener('pointermove', e => { const r = main.canvas.getBoundingClientRect(); vant.pointer(main.id, (e.clientX - r.left) * main.d, (e.clientY - r.top) * main.d) })
    main.canvas.addEventListener('pointerleave', () => vant.pointer(main.id, -9999, -9999))
  }
  for (const f of $$('.flag')) {
    const c = document.createElement('canvas'); c.style.width = '168px'; c.style.height = '120px'; f.append(c); f.classList.add('live')
    scene(c, () => [[f.dataset.flag, 0, 20, 117, 78]])
  }
  if (!calm) requestAnimationFrame(t => { last = t; tick(t) })
})

// ---- running programs ----
let worker, job
function compile(kind, source) {
  job?.({ kind: 'stopped' })
  return new Promise(done => {
    if (!worker) { worker = new Worker('worker.js'); worker.onmessage = e => e.data.kind === 'started' ? (job.timer = setTimeout(stop, 6000)) : (clearTimeout(job?.timer), job?.(e.data)) }
    function stop() { worker.terminate(); worker = null; done({ kind: 'bad', late: true, text: 'Stopped after 6 seconds.' }) }
    job = r => { job = null; done(r) }
    worker.postMessage({ kind, source })
  })
}
async function run(source, output, took, button) {
  button.disabled = true; took.textContent = 'Compiling'
  const r = await compile('run', source)
  button.disabled = false
  if (r.kind === 'stopped') return
  output.hidden = false
  output.textContent = r.text || 'The program printed nothing.'
  output.classList.toggle('bad', r.kind === 'bad')
  took.textContent = r.bytes ? `Compiled in ${r.ms.toFixed(1)} ms to ${(r.bytes / 1024).toFixed(1)} KB` : r.late ? 'It took too long' : r.kind === 'bad' ? 'It did not compile' : ''
}
const area = $('.editor textarea'), view = $('.editor code')
if (area) {
  const paint = () => {
    if (!vant) { view.textContent = area.value + '\n'; return }
    const t = new TextEncoder().encode(area.value), at = Number(vant.room(BigInt(t.length)))
    new Uint8Array(vant.memory.buffer, at, t.length).set(t)
    const n = Number(vant.color()), p = Number(vant.colored_at())
    view.innerHTML = new TextDecoder().decode(new Uint8Array(vant.memory.buffer, p, n)) + '\n'
  }
  const sync = () => { view.parentNode.scrollTop = area.scrollTop; view.parentNode.scrollLeft = area.scrollLeft }
  const play = () => run(area.value, $('.desk .output'), $('.bar-tools .took'), $('.bar-tools .run'))
  const load = text => { area.value = text; area.scrollTop = 0; paint(); sync() }
  area.addEventListener('input', paint); area.addEventListener('scroll', sync)
  area.addEventListener('keydown', e => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); play() }
    else if (e.key === 'Enter') { e.preventDefault(); const before = area.value.slice(0, area.selectionStart), line = before.slice(before.lastIndexOf('\n') + 1); area.setRangeText('\n' + line.match(/^ */)[0] + (/[{([]$/.test(line) ? '    ' : ''), area.selectionStart, area.selectionEnd, 'end'); paint() }
  })
  $('.bar-tools .run').addEventListener('click', play)
  $('.bar-tools .format').addEventListener('click', async () => { const r = await compile('format', area.value); if (r.kind === 'ok') { area.value = r.text; paint() } else if (r.kind === 'bad') { $('.desk .output').textContent = r.text } })
  $('.bar-tools select').addEventListener('change', e => { load(e.target.value); play() })
  for (const s of $$('.part .sample, .hero .sample')) {
    const source = () => $('.code', s).textContent
    $('.run', s)?.addEventListener('click', e => run(source(), $('.output', s), $('.took', s), e.target))
    $('.edit', s)?.addEventListener('click', () => { load(source()); $('#playground').scrollIntoView(); play() })
  }
}
