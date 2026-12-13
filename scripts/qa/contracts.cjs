const fs = require('node:fs')
const path = require('node:path')
const ts = require('typescript')
const root = path.resolve(__dirname, '../..')
function walk(dir) {
  const files = []
  for (const item of fs.readdirSync(path.join(root, dir), { withFileTypes: true })) {
    const name = dir + '/' + item.name
    if (item.isDirectory()) files.push(...walk(name))
    else if (name.endsWith('.ts') && !name.endsWith('.d.ts')) files.push(name)
  }
  return files
}
function parse(name) {
  return ts.createSourceFile(
    name,
    fs.readFileSync(path.join(root, name), 'utf8'),
    ts.ScriptTarget.Latest,
    true
  )
}
function inventory() {
  const registrations = [],
    calls = [],
    methods = [],
    declarations = [],
    events = []
  for (const name of [...walk('src/main'), ...walk('src/preload'), 'src/shared/preload-api.ts']) {
    const source = parse(name)
    const main = name.startsWith('src/main/')
    function visit(node, method) {
      if (ts.isInterfaceDeclaration(node) && node.name.text === 'PreloadAPI') {
        for (const item of node.members) declarations.push(item.name.getText(source))
      }
      if (
        ts.isVariableDeclaration(node) &&
        node.name.getText(source) === 'api' &&
        name === 'src/preload/index.ts'
      ) {
        const obj = ts.isSatisfiesExpression(node.initializer)
          ? node.initializer.expression
          : node.initializer
        for (const property of obj.properties) {
          const key = property.name.getText(source)
          methods.push(key)
          visit(property, key)
        }
        return
      }
      if (ts.isCallExpression(node)) {
        const call = node.expression.getText(source)
        const first = node.arguments[0]
        if (first && ts.isStringLiteralLike(first)) {
          const channel = first.text
          const line = 1 + source.getLineAndCharacterOfPosition(node.getStart()).line
          const entry = { channel, method, call, name, line, argc: node.arguments.length - 1 }
          if (
            main &&
            /^(?:ipcMain\.(?:on|handle|once)|registerUIHandler|registerManagement|registerScopedHandler|registerTypedHandler)$/.test(
              call
            )
          ) {
            const handler = node.arguments[1]
            const text = handler?.getText(source) || ''
            entry.kind = call === 'ipcMain.on' || call === 'ipcMain.once' ? 'send' : 'invoke'
            entry.optional = handler?.parameters
              ?.map((p) => !!p.questionToken || !!p.initializer)
              .slice(call === 'registerManagement' || call === 'registerUIHandler' ? 0 : 1)
            entry.params = handler?.parameters
              ?.map((p) => p.type?.getText(source) || '')
              .slice(call === 'registerManagement' || call === 'registerUIHandler' ? 0 : 1)
            entry.checks = Array.from(
              new Set(
                text.match(
                  /\b(?:canCall|validateSender|validateUiSender|isTrustedUIEvent|isValidSender|browserTabMainFrame|rendererRole|senderFrame|sender|authorizeGM|isTrustedSender|validSender|isAppEvent|validate|isTrusted|checkSender|guard|formPage|isAllowed|prepareScripts)\b/g
                ) || []
              )
            )
            registrations.push(entry)
          }
          if (!main && /^(?:ipcRenderer\.(?:invoke|send|sendSync)|request|invoke)$/.test(call)) {
            entry.kind =
              call === 'ipcRenderer.send' || call === 'ipcRenderer.sendSync' ? 'send' : 'invoke'
            entry.args = node.arguments.slice(1).map((v) => v.getText(source))
            calls.push(entry)
          }
          if (!main && (call === 'ipcRenderer.on' || call === 'subscribe')) events.push(entry)
        }
      }
      ts.forEachChild(node, (child) => visit(child, method))
    }
    visit(source)
  }
  return { registrations, calls, methods, declarations, events }
}
module.exports = { inventory, parse, root }
