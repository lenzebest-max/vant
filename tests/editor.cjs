// Runs the VS Code extension against a stand-in for the editor. usage: node tests/editor.cjs VANT
const Module = require('module'), path = require('path'), fs = require('fs'), { pathToFileURL, fileURLToPath } = require('url')
const root = path.resolve(__dirname, '..'), vant = path.resolve(process.argv[2] ?? path.join(root, 'target/release/vant' + (process.platform === 'win32' ? '.exe' : '')))
const dir = path.join(root, 'tests/scratch/an editor'); fs.mkdirSync(dir, { recursive: true })
class Uri { constructor(s) { this.s = s; this.scheme = 'file'; this.fsPath = fileURLToPath(s) } static file(p) { return new Uri(pathToFileURL(p).href) } static parse(s) { return new Uri(s) } toString() { return this.s.replace(/^file:\/\/\/([A-Za-z]):/, (_, d) => `file:///${d.toLowerCase()}%3A`) } }
const box = (...names) => class { constructor(...a) { names.forEach((n, i) => this[n] = a[i]) } }
class Range { constructor(a, b, c, d) { this.start = { line: a, character: b }; this.end = { line: c, character: d } } }
const events = {}, providers = {}, found = new Map(), warnings = [], nothing = { dispose() {} }
const on = n => f => { events[n] = f; return nothing }, give = n => (l, p) => { providers[n] = p; return nothing }
class WorkspaceEdit { constructor() { this.all = [] } set(u, e) { this.all.push([u, e]) } }
const docs = ['broken', 'good'].map(n => { const f = path.join(dir, n + '.vant'), t = n === 'good' ? 'fn double(n: int) -> int = n * 2\n\nfn main() {\n  print(double(4))\n}\n' : 'fn main() {\n    let n = 1\n    n += 1\n    print(n)\n}\n'; fs.writeFileSync(f, t); return { languageId: 'vant', uri: Uri.file(f), fileName: f, version: 1, getText: () => t } })
const vscode = {
  Uri, Range, WorkspaceEdit, TextEdit: box('range', 'newText'), Diagnostic: box('range', 'message', 'severity'), Hover: box('contents'), MarkdownString: box('value'), Location: box('uri', 'range'), CompletionItem: box('label', 'kind'), CodeAction: box('title', 'kind'), CodeActionKind: { QuickFix: 1 },
  window: { showWarningMessage: m => warnings.push(m), showInformationMessage() {}, createOutputChannel: () => ({ append: t => process.stderr.write(t), dispose() {} }) }, commands: { registerCommand: () => nothing },
  workspace: { isTrusted: true, workspaceFolders: [{ uri: Uri.file(dir) }], textDocuments: docs, getConfiguration: () => ({ get: () => vant }), onDidOpenTextDocument: on('open'), onDidChangeTextDocument: on('change'), onDidSaveTextDocument: on('save'), onDidCloseTextDocument: on('close') },
  languages: { createDiagnosticCollection: () => ({ set: (u, d) => found.set(path.basename(u.fsPath), d), delete() {}, clear() {} }), registerHoverProvider: give('hover'), registerDefinitionProvider: give('definition'), registerCompletionItemProvider: give('completion'), registerDocumentFormattingEditProvider: give('format'), registerCodeActionsProvider: give('action') },
}
const load = Module._load; Module._load = (n, ...a) => n === 'vscode' ? vscode : load(n, ...a)
const ext = require('../editors/vscode/extension.js'); let bad = 0, n = 0
const expect = (name, ok, got) => { n++; if (!ok) { bad++; console.log('FAIL ' + name, JSON.stringify(got)?.slice(0, 500)) } }
;(async () => {
  await ext.activate({ subscriptions: [] }); const [broken, good] = docs, p = { line: 3, character: 10 }
  const h = await providers.hover.provideHover(good, p); expect('hover', h?.contents.value.includes('double'), h)
  const d = await providers.definition.provideDefinition(good, p); expect('definition', d[0]?.range.start.line === 0 && path.basename(d[0].uri.fsPath) === 'good.vant', d)
  const f = await providers.format.provideDocumentFormattingEdits(good); expect('formatting', f[0]?.newText.includes('    print(double(4))'), f)
  const c = await providers.completion.provideCompletionItems(good, p); expect('completion', c.some(x => x.label === 'double'), c.length)
  const e = found.get('broken.vant'); expect('problems', e?.[0]?.code === 'E0303' && e[0].severity === 0 && e[0].range.start.line === 2, e); expect('no problems in good code', found.get('good.vant')?.length === 0, found.get('good.vant'))
  const a = await providers.action.provideCodeActions(broken, e[0].range, { diagnostics: e }); expect('fix', a[0]?.edit.all[0]?.[1][0]?.newText === 'var', a)
  events.change({ document: { ...broken, version: 2, getText: () => 'fn main() {}\n' }, contentChanges: [1] }); await providers.hover.provideHover(broken, p); expect('problems go away', found.get('broken.vant').length === 0, found.get('broken.vant'))
  await ext.deactivate(); expect('no warnings', warnings.length === 0, warnings)
  console.log(`${n - bad} of ${n} editor checks passed`); process.exit(bad ? 1 : 0)
})()
