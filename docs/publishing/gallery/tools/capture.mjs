// Playwright: set PLAYWRIGHT_MODULE to its index.mjs (file:///...) if it is not installed here.
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const [out, w, h] = [process.argv[2], +process.argv[3] || 1120, +process.argv[4] || 700];
const base = 'http://127.0.0.1:47899/';
const browser = await chromium.launch({ channel: 'msedge', headless: true });
const off = ((10 - new Date().getUTCHours()) + 36) % 24 - 12; // local clock ~10 AM
const tz = off === 0 ? 'Etc/GMT' : `Etc/GMT${off > 0 ? '-' : '+'}${Math.abs(off)}`;
const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 2, timezoneId: tz, locale: 'en-US' });
const connected = { type: 'zoom_status', state: 'connected', detail: '', reason: '' };
await page.route('**/api/zoom', r => r.fulfill({ json: connected }));
await page.addInitScript(() => {
  const Orig = window.WebSocket;
  window.WebSocket = class extends Orig {
    constructor(...a) { super(...a); }
    set onmessage(fn) { super.onmessage = (ev) => fn(rewrite(ev)); }
    get onmessage() { return super.onmessage; }
    addEventListener(type, fn, o) { if (type === 'message') return super.addEventListener(type, (ev) => fn(rewrite(ev)), o); return super.addEventListener(type, fn, o); }
  };
  function rewrite(ev) {
    try { const d = JSON.parse(ev.data); if (d && d.type === 'zoom_status') { d.state = 'connected'; d.detail = ''; d.reason = ''; return new MessageEvent('message', { data: JSON.stringify(d) }); } } catch {}
    return ev;
  }
});
page.on('pageerror', e => console.log('pageerror', e.message));
await page.goto(base, { waitUntil: 'networkidle' });
await page.waitForTimeout(1200);
const nav = page.locator('aside nav button');
const shot = async (n) => { await page.waitForTimeout(600); await page.screenshot({ path: `${out}/${n}.png` }); console.log(n); };
await nav.nth(0).click(); await page.waitForTimeout(600);
await page.getByText(/^Filters & Sort/).first().click();

await shot('1-live');
await nav.nth(1).click(); await shot('2-records');
await page.locator('tbody tr').nth(1).click(); await page.waitForTimeout(900);
await page.getByRole('tab', { name: /Reactions/ }).click(); await shot('3-reactions');
await page.keyboard.press('Escape'); await page.waitForTimeout(300);
await nav.nth(2).click(); await shot('4-roster');
await page.getByRole('button', { name: /^Name Matching/ }).first().click(); await shot('4-aliases');
await browser.close();
