// Drive the real Afterword WebView2 window over CDP (no OS input, nothing brought to front).
// Start the app with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9223,
// RECAP_DEV_WINDOW="x,y" (e.g. a second monitor) and RECAP_DEV_NO_SHORTCUT=1, then:
//   node scripts/cdp.mjs targets
//   node scripts/cdp.mjs eval "<js expression, may await>" [urlPart]
//   node scripts/cdp.mjs shot out.png [urlPart]
import fs from 'node:fs';

const PORT = process.env.CDP_PORT || 9223;
const [cmd, a, b] = process.argv.slice(2);

const list = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
if (cmd === 'targets') {
  console.log(list.map((t) => `${t.type} ${t.url}`).join('\n'));
  process.exit(0);
}
const part = cmd === 'eval' ? b : b;
const page = list.find((t) => t.type === 'page' && (!part || t.url.includes(part)));
if (!page) throw new Error('no page target');
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
let id = 0;
const pending = new Map();
ws.onmessage = (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) {
    pending.get(m.id)(m);
    pending.delete(m.id);
  }
};
const send = (method, params = {}) => new Promise((r) => {
  const i = ++id;
  pending.set(i, r);
  ws.send(JSON.stringify({ id: i, method, params }));
});
if (cmd === 'eval') {
  const r = await send('Runtime.evaluate', { expression: `(async () => (${a}))()`, awaitPromise: true, returnByValue: true });
  console.log(JSON.stringify(r.result?.result?.value ?? r.result?.exceptionDetails ?? r.error, null, 1));
} else if (cmd === 'shot') {
  const r = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(a, Buffer.from(r.result.data, 'base64'));
  console.log('saved', a);
}
ws.close();
