// Run with Bun against the packaged site. Keep the browser off the network.
import assert from 'node:assert/strict';
import { resolve, sep } from 'node:path';
import { chromium } from 'playwright-core@1.63.0';

const site = resolve(import.meta.dir, '../../site');
const browser = await chromium.launch({ args: ['--disable-webgpu', '--mute-audio'] });
try {
  for (const mobile of [false, true]) {
    const page = await browser.newPage({
      viewport: mobile ? { width: 375, height: 812 } : { width: 1440, height: 1000 },
      isMobile: mobile, hasTouch: mobile, colorScheme: mobile ? 'dark' : 'light',
      reducedMotion: 'reduce', serviceWorkers: 'block',
    });
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      const path = resolve(site, '.' + (url.pathname === '/' ? '/index.html' : url.pathname));
      if (url.origin !== 'https://demo.test' || !path.startsWith(site + sep)) return route.abort();
      return route.fulfill({ path });
    });
    await page.goto('https://demo.test/', { waitUntil: 'domcontentloaded' });
    await page.locator('#sandbox[aria-busy=false] canvas#demo').waitFor();

    const press = locator => mobile ? locator.tap() : locator.click();
    const field = page.getByRole('textbox', { name: 'Search emoji', exact: true }).first();
    async function explore(scene) {
      await press(page.locator('#explore'));
      await press(page.locator(`button[data-scene="${scene}"]`));
    }
    async function search() {
      await explore('emoji');
      await field.waitFor();
      await page.keyboard.type('rocket');
      assert.deepEqual(await page.evaluate(() => [document.activeElement.ariaLabel, document.activeElement.value]),
        ['Search emoji', 'rocket']);
    }

    await search();
    await page.keyboard.press('Enter');
    const draft = page.locator('textarea[aria-label="Message"]:focus');
    assert.equal(await draft.inputValue(), '🚀');
    for (const [scene, button] of [['thread', 'Close the thread'], ['call-6', 'Leave'], ['calendar-week', 'Find in calendar']]) {
      await explore(scene);
      await page.getByRole('button', { name: button, exact: true }).waitFor();
      await search();
      await page.keyboard.press('Escape');
      await field.waitFor({ state: 'hidden' });
    }
    await search();
    await page.keyboard.press('Enter');
    assert.equal(await draft.inputValue(), '🚀🚀');
    await page.close();
  }
} finally {
  await browser.close();
}
