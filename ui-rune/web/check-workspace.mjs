// Follow projects through the packaged workspace with only synthetic, local data.
import assert from 'node:assert/strict';
import { resolve, sep } from 'node:path';
import { chromium } from 'playwright-core@1.63.0';

const site = resolve(import.meta.dir, '../../site');
const webgpu = process.argv.includes('--webgpu');
const args = ['--mute-audio'];
if (!webgpu) args.push('--disable-webgpu');
else if (process.platform === 'linux') {
  // Headless Chromium needs Vulkan enabled to see the Linux GPU.
  args.push('--use-angle=vulkan', '--enable-features=Vulkan', '--disable-vulkan-surface', '--ozone-platform=headless');
}
const browser = await chromium.launch({ args });
try {
  for (const mobile of [false, true]) {
    const page = await browser.newPage({
      viewport: mobile ? { width: 375, height: 812 } : { width: 1440, height: 1000 },
      isMobile: mobile, hasTouch: mobile, colorScheme: mobile ? 'dark' : 'light',
      reducedMotion: 'reduce', serviceWorkers: 'block',
    });
    page.setDefaultTimeout(10000);
    const rejected = [];
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      const path = resolve(site, '.' + (url.pathname === '/' ? '/index.html' : url.pathname));
      if (url.origin !== 'https://demo.test' || !path.startsWith(site + sep)) {
        rejected.push(url.origin);
        return route.abort();
      }
      return route.fulfill({ path });
    });
    await page.goto('https://demo.test/', { waitUntil: 'domcontentloaded' });
    const canvas = page.locator('#sandbox[aria-busy=false] canvas#demo');
    await canvas.waitFor();
    // After presentation the canvas is bound to its context type. A fallback
    // to 2D must not silently pass a WebGPU run.
    const renderer = webgpu ? 'webgpu' : '2d';
    assert(await canvas.evaluate((el, type) => Boolean(el.getContext(type)), renderer), `Expected a ${renderer} demo canvas`);
    const sandbox = page.locator('#sandbox');
    const option = name => sandbox.getByRole('option', { name });
    const button = name => sandbox.getByRole('button', { name, exact: true });
    const item = name => sandbox.getByRole('listitem', { name, exact: true });
    const press = locator => mobile ? locator.tap() : locator.click();
    // Rune paints into the canvas. Hit the bounds from its accessibility tree.
    async function hit(locator) {
      await locator.waitFor();
      const rect = await locator.boundingBox();
      assert(rect);
      const x = rect.x + rect.width / 2;
      const y = rect.y + rect.height / 2;
      if (mobile) await page.touchscreen.tap(x, y);
      else await page.mouse.click(x, y);
    }
    async function explore(scene) {
      await press(page.locator('#explore'));
      await press(page.locator(`[data-scene="${scene}"]`));
    }
    async function type(text) {
      await page.keyboard.press('Control+a');
      await page.keyboard.type(text);
    }
    async function message(text) {
      await page.waitForFunction(text => document.querySelector('#sandbox [role="main"], #sandbox main')?.textContent.includes(text), text);
    }

    if (!mobile) {
      // CPU painting can ignore blur layers. Check the actual avatar inside
      // the circle, away from its outline, before and after both toggles.
      await press(page.getByRole('link', { name: 'Try the demo' }));
      const thanks = sandbox.getByRole('article', { name: /\. Thanks \w+!$/ });
      const waiting = sandbox.getByRole('list', { name: 'Waiting on you' });
      async function avatarDetail() {
        // Sample the presented pixels. A WebGPU canvas has no 2D readback.
        const clip = await thanks.getByRole('img').boundingBox();
        assert(clip);
        const png = await page.screenshot({ clip });
        return page.evaluate(async bytes => {
          const image = await createImageBitmap(new Blob([new Uint8Array(bytes)], { type: 'image/png' }));
          const { width, height } = image;
          const ctx = new OffscreenCanvas(width, height).getContext('2d');
          ctx.drawImage(image, 0, 0);
          image.close();
          const row = ctx.getImageData(width / 4, height / 2, width / 2, 1).data;
          let contrast = 0;
          for (let i = 4; i < row.length; i++) contrast = Math.max(contrast, Math.abs(row[i] - row[i - 4]));
          return contrast;
        }, Array.from(png));
      }
      const original = await avatarDetail();
      assert(original > 50, 'the fixture avatar has sharp details');
      assert.match(await waiting.ariaSnapshot(), /Clara:/);
      for (const enabled of [true, false]) {
        await explore('notifications');
        const dialog = sandbox.getByRole('dialog', { name: 'Settings' });
        const privacy = dialog.getByRole('switch', { name: 'Streamer mode' });
        const bounds = await dialog.boundingBox();
        assert(bounds);
        await page.mouse.move(bounds.x + bounds.width * 0.67, bounds.y + bounds.height * 0.65);
        for (let step = 0; step < 10; ++step) {
          const rect = await privacy.boundingBox();
          if (rect && rect.y + rect.height < bounds.y + bounds.height - 20) break;
          await page.mouse.wheel(0, 230);
        }
        await hit(privacy);
        await dialog.getByRole('switch', { name: 'Streamer mode', checked: enabled }).waitFor();
        await hit(dialog.getByRole('button', { name: 'Close settings' }));
        await dialog.waitFor({ state: 'hidden' });
        assert.equal((await waiting.ariaSnapshot()).includes('Clara:'), !enabled);
        assert.equal((await thanks.ariaSnapshot()).includes('Clara'), !enabled);
        const detail = await avatarDetail();
        if (enabled) assert(detail < original / 4, `the ${renderer} canvas still shows the original face`);
        else assert.equal(detail, original, 'the original avatar returns');
      }
    }

    await explore('planning');
    await hit(button('View recap'));
    await hit(button('Play here'));
    await button('Full screen').waitFor();
    await button(/Play from .*Clara Whitmore/).first().waitFor();

    await explore('gif');
    await button('Send GIF, Heart').waitFor();
    await page.keyboard.type('rocket');
    await button('Send GIF, Heart').waitFor({ state: 'hidden' });
    assert.equal(await button(/Send GIF,/).count(), 1);
    await hit(button('Send GIF, Rocket launch'));
    await message('[Image]');
    await explore('forward');
    await hit(option('Theo Hartley (You)'));
    await page.locator('textarea[aria-label="Optional message"]:focus').waitFor({ state: 'attached' });
    await page.keyboard.type('For the next review');
    await hit(sandbox.getByRole('button', { name: 'Forward', exact: true, disabled: false }));
    await sandbox.getByRole('dialog', { name: 'Forward message' }).waitFor({ state: 'hidden' });
    await explore('notes');
    await button('Open original message from Clara Whitmore').waitFor();
    await message('For the next review');

    const chooser = page.waitForEvent('filechooser');
    await hit(button('Attach files'));
    const content = Buffer.from('# Launch checklist\nTest the invite on a phone.');
    await (await chooser).setFiles({ name: 'launch.md', mimeType: 'text/markdown', buffer: content });
    await hit(sandbox.getByRole('button', { name: 'Send', exact: true, disabled: false }));
    await message('Test the invite on a phone.');
    const saved = page.waitForEvent('download');
    await hit(button('Save to Downloads'));
    const download = await saved;
    assert.deepEqual(await Bun.file(await download.path()).bytes(), new Uint8Array(content));

    await explore('search-query');
    await hit(option(/Felix Calder in Builds.*queue depth alert/));
    await hit(button('Follow'));
    await hit(button('Following'));
    await button('Follow').waitFor();
    await hit(button('Close the thread'));
    await hit(button('Files'));
    await sandbox.getByRole('listitem', { name: /Nightly report.md/ }).waitFor();
    assert.equal(await sandbox.getByRole('listitem', { name: /On-call rota/ }).count(), 0);
    await explore('files');
    await sandbox.getByRole('listitem', { name: /On-call rota/ }).waitFor();

    // One thread ends with my reply. Another has a reply to my post.
    // A third in a different channel must stay unread until acknowledged.
    const thread = item('Staging deploy failing');
    const incoming = item(/^Postmortem notes .+, unread$/);
    const reply = item(/^Unread\. Felix Calder replied\. Incidents/);
    const other = item(/^Unread\. Clara Whitmore replied\. General/);
    if (mobile) {
      await explore('activity');
      await other.waitFor();
      await hit(reply);
    } else {
      await thread.waitFor();
      await hit(incoming);
      await item(/^Postmortem notes .+Files tab\.$/).waitFor();
      await hit(item(/^Postmortem notes .+Files tab\.$/));
    }
    await button('Following').waitFor();
    await message('Read them, looks complete.');
    await explore('activity');
    await item(/^Felix Calder replied\. Incidents/).waitFor();
    await other.waitFor();
    await item(/^Unread\. Camille Durand invited/).waitFor();
    assert.equal(await item(/^Unread\. Tobias Lindgren replied\. Incidents/).count(), 0);
    assert.equal(await incoming.count(), 0);
    await hit(button('Mark all read'));
    await other.waitFor({ state: 'hidden' });
    if (!mobile) assert.equal(await item('Waitlist launch, unread').count(), 0);

    await explore('org');
    await hit(button(/Sloane Avery, Product Designer/));
    await hit(button('Back'));
    await hit(button('Chat'));
    await button('View recap').waitFor();
    await message('I’ll put both in the prototype.');

    await explore('new-group');
    await hit(option(/Sloane Avery/));
    await button('Remove Sloane Avery').waitFor();
    await hit(option(/Clara Whitmore/));
    await hit(option(/New group with Sloane Avery, Clara Whitmore/));
    await button('Attach files').waitFor();
    await page.keyboard.type('Prototype run tonight');
    await page.keyboard.press('Enter');
    await message('Prototype run tonight');
    await explore('notes');
    await message('Test the invite on a phone.');
    await explore('search-query');
    await option(/queue depth alert/).waitFor();
    await type('Prototype run');
    await hit(option(/Prototype run tonight/));
    await message('Prototype run tonight');

    await explore('suggested-reaction');
    await hit(button('Approve suggested like reaction'));
    await button('like, 1').waitFor();
    await explore('thread');
    await button('Following').waitFor();
    await message("Thanks, I'll rerun the pipeline once it's in.");
    await hit(button(/Insert the suggested draft.*migration/));
    await hit(sandbox.getByRole('button', { name: 'Send', exact: true, disabled: false }));
    await button('Go to quoted message').waitFor();
    if (!mobile) await thread.waitFor();
    await explore('notes');
    await message('Test the invite on a phone.');
    await explore('thread');
    await message('Tobias, I’ll check the queue after the next run');
    await button('Go to quoted message').waitFor();
    if (!mobile) await thread.waitFor();
    await hit(button('Following'));
    await button('Follow').waitFor();
    await thread.waitFor({ state: 'hidden' });

    await explore('agents');
    const settings = sandbox.getByRole('dialog', { name: 'Settings' });
    const server = settings.getByRole('switch', { name: 'MCP server' });
    const remove = settings.getByRole('button', { name: 'Remove', exact: true });
    await button('Review drafts').waitFor();
    assert.equal(await remove.count(), 2);
    assert.doesNotMatch(await sandbox.ariaSnapshot(), /mcp-auth.json|Feed address|Token/);
    await hit(server);
    await remove.first().waitFor({ state: 'hidden' });
    await hit(server);
    await hit(remove.first());
    await hit(settings.getByRole('button', { name: 'Confirm remove?' }));
    await sandbox.getByRole('group', { name: 'Larkspur Assistant' }).waitFor({ state: 'hidden' });
    await hit(button('Review drafts'));
    await button(/Insert the suggested draft.*spacing/).waitFor();
    await explore('agents');
    await sandbox.getByRole('group', { name: 'Design Notebook' }).waitFor();
    assert.equal(await remove.count(), 1);

    await explore('activity');
    await hit(sandbox.getByRole('listitem', { name: /Camille Durand invited/ }));
    await sandbox.getByRole('dialog', { name: 'Launch planning' }).waitFor();
    await hit(button('Open chat'));
    await button('View recap').waitFor();
    await explore('schedule');
    const series = sandbox.getByRole('radio', { name: 'Series' });
    await series.waitFor();
    await page.keyboard.type('Review practice');
    await hit(series);
    await hit(sandbox.getByRole('menuitemcheckbox', { name: 'Every day' }));
    await hit(button('Save'));
    const event = sandbox.getByRole('dialog', { name: 'Review practice' });
    await event.waitFor();
    assert.match(await event.ariaSnapshot(), /Repeats/);

    assert.deepEqual(errors, []);
    assert.deepEqual(rejected, []);
    await page.close();
  }
} finally {
  await browser.close();
}
