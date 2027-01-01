// Connects VS Code to `vant lsp`. It speaks the protocol directly, so there is nothing to install.
const vscode = require('vscode'), { spawn } = require('child_process'), path = require('path')
let server, problems, output

class Server {
  constructor(command, folder) {
    this.next = 0; this.waiting = new Map(); this.data = Buffer.alloc(0); this.can = {}
    this.process = spawn(command, ['lsp'], { cwd: folder, windowsHide: true })
    this.process.on('error', e => this.stopped(`Vant could not be started (${e.message}). Set "vant.path" in the settings.`))
    this.process.on('exit', code => { if (!this.ending) this.stopped(`The Vant language server stopped (${code}). Use "Vant: Restart the language server".`) })
    this.process.stdin.on('error', () => {})
    this.process.stderr.on('data', d => output.append(String(d)))
    this.process.stdout.on('data', d => this.read(d))
  }
  stopped(why) { this.dead = true; for (const w of this.waiting.values()) w(null); this.waiting.clear(); vscode.window.showWarningMessage(why) }
  read(chunk) {
    this.data = Buffer.concat([this.data, chunk])
    for (;;) {
      const head = this.data.indexOf('\r\n\r\n'); if (head < 0) return
      const size = +/content-length: *(\d+)/i.exec(this.data.toString('latin1', 0, head))?.[1], end = head + 4 + size
      if (this.data.length < end) return
      const m = JSON.parse(this.data.toString('utf8', head + 4, end)); this.data = this.data.subarray(end)
      if (m.id !== undefined && this.waiting.has(m.id)) { this.waiting.get(m.id)(m.result ?? null); this.waiting.delete(m.id) }
      else if (m.method === 'textDocument/publishDiagnostics') show(m.params)
    }
  }
  send(m) { if (this.dead) return; const s = JSON.stringify({ jsonrpc: '2.0', ...m }); this.process.stdin.write(`Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}`) }
  tell(method, params) { this.send({ method, params }) }
  ask(method, params) { if (this.dead) return Promise.resolve(null); return new Promise(done => { const id = ++this.next; this.waiting.set(id, done); this.send({ id, method, params }) }) }
  async end() { this.ending = true; if (this.dead) return; await Promise.race([this.ask('shutdown', null), new Promise(r => setTimeout(r, 1000))]); this.tell('exit'); this.process.stdin.end() }
}

const range = r => new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character)
const at = (doc, p) => ({ textDocument: { uri: doc.uri.toString() }, position: { line: p.line, character: p.character } })
const text = c => typeof c === 'string' ? c : Array.isArray(c) ? c.map(text).join('\n\n') : c.value ?? ''
const edits = list => (list ?? []).map(e => new vscode.TextEdit(range(e.range), e.newText))
function show({ uri, diagnostics }) {
  problems.set(vscode.Uri.parse(uri), diagnostics.map(d => { const x = new vscode.Diagnostic(range(d.range), d.message, (d.severity ?? 1) - 1); x.code = d.code; x.source = 'vant'; x.raw = d; return x }))
}

async function start() {
  const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? (vscode.window.activeTextEditor ? path.dirname(vscode.window.activeTextEditor.document.fileName) : undefined)
  server = new Server(vscode.workspace.getConfiguration('vant').get('path') || 'vant', folder)
  const r = await server.ask('initialize', { processId: process.pid, rootUri: folder ? vscode.Uri.file(folder).toString() : null, capabilities: {} })
  server.can = r?.capabilities ?? {}; server.tell('initialized', {})
  for (const d of vscode.workspace.textDocuments) opened(d)
}
const ours = d => d.languageId === 'vant' && d.uri.scheme === 'file'
const opened = d => ours(d) && server?.tell('textDocument/didOpen', { textDocument: { uri: d.uri.toString(), languageId: 'vant', version: d.version, text: d.getText() } })

function terminal(...args) {
  const e = vscode.window.activeTextEditor; if (!e || e.document.languageId !== 'vant') return vscode.window.showInformationMessage('Open a .vant file first.')
  e.document.save().then(() => {
    const t = new vscode.Task({ type: 'vant' }, vscode.TaskScope.Workspace, args[0], 'vant', new vscode.ProcessExecution(vscode.workspace.getConfiguration('vant').get('path') || 'vant', [...args, e.document.fileName]))
    vscode.tasks.executeTask(t)
  })
}

exports.activate = async context => {
  problems = vscode.languages.createDiagnosticCollection('vant'); output = vscode.window.createOutputChannel('Vant')
  const on = (...d) => context.subscriptions.push(...d), l = vscode.languages
  on(problems, output, vscode.commands.registerCommand('vant.run', () => terminal('run')), vscode.commands.registerCommand('vant.test', () => terminal('test')),
    vscode.commands.registerCommand('vant.restart', async () => { await server?.end(); problems.clear(); await start() }))
  const begin = async () => {
    await start()
    on(vscode.workspace.onDidOpenTextDocument(opened),
      vscode.workspace.onDidChangeTextDocument(e => ours(e.document) && e.contentChanges.length && server.tell('textDocument/didChange', { textDocument: { uri: e.document.uri.toString(), version: e.document.version }, contentChanges: [{ text: e.document.getText() }] })),
      vscode.workspace.onDidSaveTextDocument(d => ours(d) && server.tell('textDocument/didSave', { textDocument: { uri: d.uri.toString() } })),
      vscode.workspace.onDidCloseTextDocument(d => { if (ours(d)) { server.tell('textDocument/didClose', { textDocument: { uri: d.uri.toString() } }); problems.delete(d.uri) } }),
      l.registerHoverProvider('vant', { provideHover: async (d, p) => { const r = await server.ask('textDocument/hover', at(d, p)); return r?.contents ? new vscode.Hover(new vscode.MarkdownString(text(r.contents))) : null } }),
      l.registerDefinitionProvider('vant', { provideDefinition: async (d, p) => { const r = await server.ask('textDocument/definition', at(d, p)); return [r ?? []].flat().map(x => new vscode.Location(vscode.Uri.parse(x.uri), range(x.range))) } }),
      l.registerCompletionItemProvider('vant', { provideCompletionItems: async (d, p) => { const r = await server.ask('textDocument/completion', at(d, p)); return (r?.items ?? r ?? []).map(i => { const c = new vscode.CompletionItem(i.label, (i.kind ?? 1) - 1); c.detail = i.detail; if (i.documentation) c.documentation = text(i.documentation); return c }) } }, '.'),
      l.registerDocumentFormattingEditProvider('vant', { provideDocumentFormattingEdits: async d => edits(await server.ask('textDocument/formatting', { textDocument: { uri: d.uri.toString() }, options: { tabSize: 4, insertSpaces: true } })) }),
      l.registerCodeActionsProvider('vant', { provideCodeActions: async (d, r, c) => {
        const list = c.diagnostics.filter(x => x.raw); if (!list.length || !server.can.codeActionProvider) return []
        const got = await server.ask('textDocument/codeAction', { textDocument: { uri: d.uri.toString() }, range: { start: r.start, end: r.end }, context: { diagnostics: list.map(x => x.raw) } })
        return (got ?? []).map(a => { const x = new vscode.CodeAction(a.title, vscode.CodeActionKind.QuickFix); x.edit = new vscode.WorkspaceEdit(); for (const [u, e] of Object.entries(a.edit?.changes ?? {})) x.edit.set(vscode.Uri.parse(u), edits(e)); x.diagnostics = list; x.isPreferred = true; return x })
      } }))
  }
  // The compiler only starts in folders that the user trusts.
  if (vscode.workspace.isTrusted) await begin(); else on(vscode.workspace.onDidGrantWorkspaceTrust(begin))
}
exports.deactivate = () => server?.end()
