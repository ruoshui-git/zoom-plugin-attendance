// Playwright: set PLAYWRIGHT_MODULE to its index.mjs (file:///...) if it is not installed here.
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
import { fileURLToPath, pathToFileURL } from 'node:url';
import { copyFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
// Usage: node compose.mjs <workDir>   (workDir holds shots/*.png and icon.png; writes out/*.png)
const dir = process.argv[2];
mkdirSync(path.join(dir, 'out'), { recursive: true });
copyFileSync(fileURLToPath(new URL('./frame.html', import.meta.url)), path.join(dir, 'frame.html'));
const items = [
  ['1-live', 'Attendance that takes itself', "Who joined, who left and who came back, live. Works even when you're not the host.", 'Live'],
  ['2-records', 'Every class becomes a record', 'Late, left early and absent at a glance. Search past meetings and export to CSV or JSON.', 'Records'],
  ['3-reactions', 'Quick check-ins with Zoom reactions', 'See who answered "Yes" since any time you choose, plus reactions per person.', 'Reactions'],
  ['4-aliases', 'Zoom names matched to your roster', "\"Liam's iPhone\" is Liam Chen. Matches are remembered for next time, and everything stays on your PC.", 'Roster'],
];
const browser = await chromium.launch({ channel: 'msedge', headless: true });
for (const scale of [1, 2]) {
  const page = await browser.newPage({ viewport: { width: 1200, height: 780 }, deviceScaleFactor: scale });
  for (const [name, h, s, c] of items) {
    await page.goto(pathToFileURL(path.join(dir, 'frame.html')).href);
    await page.evaluate(({ h, s, c, img }) => {
      document.getElementById('h').textContent = h;
      document.getElementById('s').textContent = s;
      document.getElementById('chip').textContent = c;
      document.getElementById('img').src = img;
    }, { h, s, c, img: `shots/${name}.png` });
    await page.locator('#img').evaluate((img) => img.decode());
    await page.waitForTimeout(200);
    await page.screenshot({ path: path.join(dir, 'out', `gallery-${name}${scale === 2 ? '@2x' : ''}.png`) });
  }
  await page.close();
}
await browser.close();
console.log('done');
