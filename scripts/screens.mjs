// Visual review: renders every screen of the browser preview (mock backend) in headless Edge or
// Chrome via CDP, light + dark, English + Slovak, and writes PNGs to assets/screens/.
// Nothing is shown on screen and nothing plays audio.
//   npm run dev            (in another terminal)
//   node scripts/screens.mjs [filter]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const BASE = process.env.RECAP_URL || 'http://localhost:1430/';
const OUT = path.resolve('assets/screens');
const PORT = 9333;
const filter = process.argv[2];

const BROWSERS = [
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
];

// name, query, viewport, optional page action (runs in the page), wait ms
const W = { width: 1280, height: 820 };
const SCENES = [
  ['home', 'screen=home', W],
  ['home-empty', 'screen=home&empty=1', W],
  ['home-dragover', 'screen=home', W, `window.dispatchEvent(Object.assign(new Event('dragover', { cancelable: true }), { dataTransfer: { types: ['Files'] } }))`],
  ['recording', 'screen=recording', W, null, 2200],
  ['processing', 'screen=processing&still=1', W, null, 900],
  ['error', 'screen=error', W],
  ['meeting', 'screen=meeting', { width: 1440, height: 900 }],
  ['meeting-en', 'screen=meeting&meeting=en', { width: 1440, height: 900 }],
  ['meeting-notes-only', 'screen=meeting&panel=none', W],
  ['meeting-scrolled', 'screen=meeting', { width: 1440, height: 900 }, `document.querySelector('.doc-scroll').scrollTop = 520; document.querySelector('.doc-scroll').dispatchEvent(new Event('scroll'))`],
  ['ask-empty', 'screen=meeting&panel=ask', { width: 1440, height: 900 }],
  ['ask-chat', 'screen=meeting&panel=ask&chat=1', { width: 1440, height: 900 }],
  ['export-menu', 'screen=meeting', { width: 1440, height: 900 }, `document.querySelector('[aria-haspopup="menu"][aria-label]').click()`, 500],
  ['translate', 'screen=meeting', { width: 1440, height: 900 }, `[...document.querySelectorAll('.doc-foot button')].pop().click()`, 500],
  ['settings', 'screen=settings', { width: 1280, height: 900 }],
  ['consent', 'screen=home&consent=1', W, `document.querySelector('.record-btn').click()`, 500],
  ['pill', 'view=pill', { width: 420, height: 160 }, null, 1500],
  ['narrow', 'screen=home', { width: 820, height: 760 }],
];
const VARIANTS = [
  ['en', 'light'],
  ['en', 'dark'],
  ['sk', 'light'],
  ['sk', 'dark'],
];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  const exe = BROWSERS.find((b) => fs.existsSync(b));
  if (!exe) throw new Error('No Edge or Chrome found');
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'recap-screens-'));
  const proc = spawn(exe, ['--headless=new', `--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`, '--hide-scrollbars', '--mute-audio', '--force-device-scale-factor=1', 'about:blank'], { stdio: 'ignore' });
  try {
    let version;
    for (let i = 0; i < 50 && !version; i++) {
      try {
        version = await (await fetch(`http://127.0.0.1:${PORT}/json/version`)).json();
      } catch {
        await sleep(200);
      }
    }
    const page = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find((t) => t.type === 'page');
    const cdp = await connect(page.webSocketDebuggerUrl);
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    const errors = [];
    cdp.on('Runtime.exceptionThrown', (p) => errors.push(p.exceptionDetails?.exception?.description || p.exceptionDetails?.text));
    cdp.on('Runtime.consoleAPICalled', (p) => p.type === 'error' && errors.push(p.args.map((a) => a.value ?? a.description).join(' ')));
    fs.mkdirSync(OUT, { recursive: true });
    for (const [name, query, vp, action, wait = 700] of SCENES) {
      if (filter && !name.includes(filter)) continue;
      for (const [lang, theme] of VARIANTS) {
        await cdp.send('Emulation.setDeviceMetricsOverride', { width: vp.width, height: vp.height, deviceScaleFactor: 1, mobile: false });
        await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme }, { name: 'prefers-reduced-motion', value: 'no-preference' }] });
        await cdp.send('Emulation.setLocaleOverride', { locale: lang === 'sk' ? 'sk-SK' : 'en-GB' }).catch(() => {});
        const url = `${BASE}?${query}&lang=${lang}`;
        const loaded = new Promise((r) => cdp.once('Page.loadEventFired', r));
        await cdp.send('Page.navigate', { url });
        await loaded;
        await sleep(450);
        if (action) {
          await cdp.send('Runtime.evaluate', { expression: action, userGesture: true });
        }
        await sleep(wait);
        const shot = await cdp.send('Page.captureScreenshot', { format: 'png' });
        const file = path.join(OUT, `${name}-${lang}-${theme}.png`);
        fs.writeFileSync(file, Buffer.from(shot.data, 'base64'));
        console.log('saved', path.relative(process.cwd(), file));
      }
    }
    if (errors.length) {
      console.log('\nPage errors:');
      for (const e of [...new Set(errors)]) console.log(' -', e);
    } else console.log('\nNo page errors.');
    cdp.close();
  } finally {
    proc.kill();
  }
}

async function connect(url) {
  const ws = new WebSocket(url);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = rej;
  });
  let id = 0;
  const pending = new Map();
  const handlers = new Map();
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.method) {
      for (const h of handlers.get(m.method) ?? []) h(m.params);
    }
    if (m.id && pending.has(m.id)) {
      const { res, rej } = pending.get(m.id);
      pending.delete(m.id);
      m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result);
    }
  };
  const on = (method, fn) => handlers.set(method, [...(handlers.get(method) ?? []), fn]);
  return {
    send: (method, params = {}) =>
      new Promise((res, rej) => {
        const i = ++id;
        pending.set(i, { res, rej });
        ws.send(JSON.stringify({ id: i, method, params }));
      }),
    on,
    once(method, fn) {
      const wrapped = (p) => {
        handlers.set(method, (handlers.get(method) ?? []).filter((h) => h !== wrapped));
        fn(p);
      };
      on(method, wrapped);
    },
    close: () => ws.close(),
  };
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
