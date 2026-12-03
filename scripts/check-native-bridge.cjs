// Electron WebContentsViews are not always exposed as Playwright pages.
// Evaluate the security regression on the actual native page via its CDP target.
const [endpoint, expectedUrl] = process.argv.slice(2)
async function main() {
  const targets = await (await fetch(`${endpoint}/json/list`)).json()
  const target = targets.find(item => item.url === expectedUrl)
  if (!target) throw new Error('Native page target not found')
  const ws = new WebSocket(target.webSocketDebuggerUrl)
  const result = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('Native page evaluation timed out')), 6000)
    ws.onerror = () => { clearTimeout(timer); reject(new Error('CDP connection failed')) }
    ws.onmessage = event => {
      const reply = JSON.parse(event.data)
      if (reply.id !== 1) return
      clearTimeout(timer)
      if (reply.error || reply.result?.exceptionDetails) reject(new Error(JSON.stringify(reply)))
      else resolve(reply.result.result.value)
    }
    ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: {
      awaitPromise: true, returnByValue: true,
      expression: `new Promise(resolve => {
        const callId = 'security-regression';
        const timer = setTimeout(() => resolve({timeout: true}), 3000);
        const handler = event => {
          if (event.data?.type !== 'zhi-chrome-api-result' || event.data.callId !== callId) return;
          clearTimeout(timer);
          window.removeEventListener('message', handler);
          resolve(event.data);
        };
        window.addEventListener('message', handler);
        window.postMessage({type: 'zhi-chrome-api-call', callId, method: 'bookmarks.getTree', extensionId: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', args: []}, '*');
      })`
    } }))
  }).finally(() => ws.close())
  console.log(JSON.stringify(result))
}
main().catch(error => { console.error(error); process.exitCode = 1 })
