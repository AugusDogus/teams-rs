// Exercise the packaged player without an account, devices or external requests.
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
    const clips = [];
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      const path = resolve(site, '.' + (url.pathname === '/' ? '/index.html' : url.pathname));
      if (url.origin !== 'https://demo.test' || !path.startsWith(site + sep)) return route.abort();
      const media = url.pathname.match(/^\/stories\/(review|launch|mobile|incident|standup|palette)\.js$/);
      if (media) clips.push(media[1]);
      return route.fulfill({ path });
    });
    await page.addInitScript(phone => {
      // Exercise the viewport fallback as well as Chromium's Fullscreen API.
      if (phone) Object.defineProperty(document, 'fullscreenEnabled', { value: false });
      const play = HTMLVideoElement.prototype.play;
      HTMLVideoElement.prototype.play = function () {
        window.clip = this;
        return play.call(this);
      };
    }, mobile);
    await page.goto('https://demo.test/', { waitUntil: 'domcontentloaded' });
    await page.locator('#sandbox[aria-busy=false] canvas#demo').waitFor();
    const sandbox = page.locator('#sandbox');
    const expand = page.locator('#expand');
    const button = name => sandbox.getByRole('button', { name, exact: true });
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
    // CSS resizes the host before Rune publishes the new control bounds.
    async function resized(selector = '#main-pane') {
      await page.waitForFunction(selector => {
        const canvas = document.querySelector('#demo');
        const pane = document.querySelector(selector);
        return pane?.clientHeight === canvas.clientHeight && canvas.width === canvas.clientWidth;
      }, selector);
    }
    async function fullscreen() {
      await hit(button('Full screen'));
      await button('Exit full screen').waitFor();
      await expand.waitFor({ state: 'hidden' });
      await resized('#video-fullscreen-panel');
      assert.equal(await sandbox.getByRole('combobox', { name: 'Playback speed' }).count(), 1);
      await page.waitForFunction(() => document.querySelector('#sandbox').clientHeight === innerHeight);
    }
    async function inline(expanded) {
      await button('Full screen').waitFor();
      await expand.waitFor();
      await resized();
      assert.equal(await expand.getAttribute('aria-expanded'), String(expanded));
      assert.equal(await sandbox.getByRole('dialog').count(), 0);
    }
    async function restored(expanded) {
      await inline(expanded);
      assert.equal(await page.evaluate(() => window.clip.currentTime), pausedAt);
      assert.equal(await page.evaluate(() => window.clip.playbackRate), 0.5);
    }

    assert.equal(await page.locator('#try-recording, [data-scene="video"]').count(), 0);
    await press(page.getByRole('link', { name: 'Try the demo' }));
    const stage = await page.locator('#try').boundingBox();
    assert(stage && stage.y >= 0 && stage.y + stage.height <= page.viewportSize().height);
    if (mobile) await hit(button('Show sidebar'));
    await hit(button('Recordings'));
    const grid = button(/Design review.*Local/);
    await grid.waitFor();
    const library = sandbox.getByRole('list', { name: 'Recordings' });
    assert.equal(await library.getByRole('button').count(), 6);
    await hit(sandbox.getByRole('radio', { name: 'List' }));
    const row = sandbox.getByRole('listitem', { name: 'Design review, Local' });
    await row.waitFor();
    assert.deepEqual(clips, []);
    await hit(row);
    await hit(sandbox.getByRole('combobox', { name: 'Playback speed' }));
    await hit(sandbox.getByRole('option', { name: '0.5×', exact: true }));
    await hit(button(/Play from .*Theo Hartley/));
    await page.waitForFunction(() => window.clip?.currentTime >= 3.282 && !window.clip.paused);
    await hit(button('Pause').first());
    await page.waitForFunction(() => window.clip.paused);
    const pausedAt = await page.evaluate(() => window.clip.currentTime);
    assert(pausedAt >= 3.282 && pausedAt < 7.567);

    await fullscreen();
    if (mobile) await page.keyboard.press('Escape');
    else {
      await page.waitForFunction(() => document.fullscreenElement === document.documentElement);
      await page.evaluate(() => document.exitFullscreen());
    }
    await restored(false);
    if (mobile) {
      // The player's exit overlaps the demo's expand button after resize.
      // One tap must never activate both.
      await fullscreen();
      await hit(button('Exit full screen'));
      await restored(false);
    }
    await press(expand);
    await page.waitForFunction(() => document.querySelector('#sandbox').clientHeight === innerHeight);
    await resized();
    await fullscreen();
    await hit(button('Exit full screen'));
    await restored(true);
    await fullscreen();
    await page.keyboard.press('Escape');
    await restored(true);
    await press(expand);
    await resized();
    await hit(button('Back'));
    await row.waitFor();
    await hit(sandbox.getByRole('radio', { name: 'Grid' }));
    await hit(grid);
    await hit(button(/Play from .*Sloane Avery/));
    await page.waitForFunction(() => !window.clip.paused);
    const playing = await page.evaluateHandle(() => {
      const video = window.clip;
      const state = { video, interrupted: false };
      video.addEventListener('pause', () => {
        if (!video.ended) state.interrupted = true;
      });
      return state;
    });
    await fullscreen();
    await hit(button('Exit full screen'));
    await inline(false);
    // Slow renderers can take longer than the 11-second clip to resize.
    assert(await playing.evaluate(({ video, interrupted }) =>
      video === window.clip && !interrupted && (!video.paused || video.ended)));
    await playing.dispose();
    await explore('chat');
    await page.waitForFunction(() => window.clip.paused && !window.clip.hasAttribute('src'));
    await explore('recording');
    await grid.waitFor();
    assert.deepEqual(clips, ['review']);

    // The dialog uses a cached transcript. Playback and download share the
    // same lazy media request. A new recap starts with an empty search.
    await hit(sandbox.getByRole('radio', { name: 'List' }));
    await row.waitFor();
    const entry = name => library.getByRole('listitem', { name });
    const launch = entry(/Launch planning, Teams, Attendees: Clara Whitmore/);
    await hit(launch);
    const recap = sandbox.getByRole('dialog');
    await recap.waitFor();
    assert.deepEqual(clips, ['review']);
    const search = recap.getByRole('textbox', { name: 'Search transcript' });
    await recap.getByText(/fifty people/).waitFor();
    await hit(search);
    await page.keyboard.type('batches');
    await recap.getByText(/send the invites/).waitFor();
    await recap.getByText(/fifty people/).waitFor({ state: 'hidden' });
    if (!mobile) {
      const download = async name => {
        const received = page.waitForEvent('download');
        await hit(button(name));
        const file = await received;
        assert.equal(await file.failure(), null);
        return file;
      };
      const transcript = await download('Download');
      assert.equal(transcript.suggestedFilename(), 'Launch planning.vtt');
      const vtt = await Bun.file(await transcript.path()).text();
      assert.match(vtt, /^WEBVTT/);
      assert.match(vtt, /00:00:04.633 --> 00:00:08.712\n<v Felix Calder>/);
      const video = await download('Download video');
      assert.equal(video.suggestedFilename(), 'Launch planning.webm');
      assert(Bun.file(await video.path()).size > 100000);
    }
    await hit(button('Play here'));
    await button('Back').waitFor();
    await page.waitForFunction(() => !window.clip.paused && window.clip.videoWidth > 0);
    await hit(button('Back'));
    await launch.waitFor();
    assert.deepEqual(clips, ['review', 'launch']);
    for (const [title, phrase, seconds] of [
      [/Search incident review, Teams, Seen in call:/, /queue had filled up/, 15],
      [/Field guide colors, Teams, Speakers:/, /warm apricot/, 13],
    ]) {
      await hit(entry(title));
      await recap.getByText(phrase).waitFor();
      await hit(button('Play recording'));
      await button('Back').waitFor();
      await page.waitForFunction(n => !window.clip.paused && Math.round(window.clip.duration) === n, seconds);
      await hit(button('Back'));
      await row.waitFor();
    }
    await hit(entry(/Ops standup, Local, No transcript/));
    await hit(button('Play'));
    await page.waitForFunction(() => !window.clip.paused && !window.clip.videoWidth);
    assert.equal(await button('Full screen').count(), 0);
    await hit(button('Transcribe'));
    await hit(button(/Play from .*Theo Hartley/));
    await page.waitForFunction(() => window.clip.currentTime >= 3.865);
    await hit(button('Back'));
    await entry(/^Ops standup, Local$/).waitFor();
    await hit(entry(/Mobile walkthrough, Local/));
    await hit(button(/Play from .*Clara Whitmore/));
    await page.waitForFunction(() => window.clip.currentTime >= 3.78 && window.clip.videoWidth > 0);
    assert.deepEqual(clips, ['review', 'launch', 'incident', 'palette', 'standup', 'mobile']);
    await page.close();
  }
} finally {
  await browser.close();
}
