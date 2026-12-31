const root = document.documentElement;
const still = document.querySelector('.still');
const expand = document.querySelector('#expand');
const zoom = document.querySelector('#zoom');
const notice = document.querySelector('#notice');
const canvas = document.querySelector('#demo');
const explore = document.querySelector('#explore');
const examples = document.querySelector('#examples');
const sandbox = document.querySelector('#sandbox');
const scenes = [...examples.querySelectorAll('button')];
const searchExamples = document.querySelector('#find-example');
const exampleList = examples.querySelector('.example-list');
const chat = scenes.find(button => button.dataset.scene === 'chat');
const featureText = scenes.map(scene => [
  scene.dataset.scene, scene.textContent, scene.dataset.keywords, scene.parentElement.querySelector('h3').textContent,
].join(' ').toLowerCase());
const themes = [...document.querySelectorAll('.orb')];
const gallery = document.querySelector('.swatches');
const themeName = document.querySelector('#see-theme span');
const swatches = themes.map(theme => {
  const button = document.createElement('button');
  const art = new Image();
  art.alt = '';
  art.loading = 'lazy';
  art.src = `stories/${theme.dataset.theme}.webp`;
  button.append(art, theme.ariaLabel);
  button.addEventListener('click', () => choose({ theme }));
  gallery.append(button);
  return button;
});
const mode = document.querySelector('#mode');
const systemDark = matchMedia('(prefers-color-scheme: dark)');
const smallPreview = matchMedia('(max-width: 660px)');
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
let followSystem = true;
let ownsFullscreen = false;
let selection = { theme: themes[0], scene: chat, dark: systemDark.matches };

function apply({ theme, scene, dark }) {
  root.dataset.theme = theme.dataset.theme;
  root.dataset.mode = dark ? 'dark' : 'light';
  mode.ariaLabel = dark ? 'Switch to light mode' : 'Switch to dark mode';
  themeName.textContent = theme.ariaLabel;
  swatches.forEach((button, index) => {
    button.ariaPressed = String(themes[index] === theme);
  });
  for (const button of [...themes, ...scenes]) {
    button.ariaPressed = String(button === theme || button === scene);
  }
}

function imagePath({ theme, scene, dark }) {
  return `shots/${scene.dataset.scene}-${theme.dataset.theme}-${dark ? 'dark' : 'light'}.webp`;
}

function renderImage(view) {
  const picture = document.createElement('picture');
  const portrait = document.createElement('source');
  const img = new Image();
  img.alt = '';
  const path = imagePath(view);
  portrait.media = smallPreview.media;
  portrait.srcset = path.replace('.webp', '-sm.webp');
  picture.append(portrait, img);
  img.src = path;
  return picture;
}

let shown = selection;
let fallbackNotice = '';
let slowStart = false;
let demo;
apply(shown);

function choose(change) {
  selection = { ...selection, ...change };
  if (!canvas.isConnected) return showPreview(selection);
  apply(selection);
  if (slowStart) return previewWhileStarting();
  if (!demo || sandbox.ariaBusy === 'true') return;
  if (change.scene) navigateDemo();
  else demo.appearance(selection.theme.dataset.theme, selection.dark);
}

// Keep the live canvas mounted. A slow download or GPU can still deliver
// its first frame, even after the visitor has explored other previews.
function previewWhileStarting() {
  const available = selection.scene.hasAttribute('data-preview');
  still.classList.toggle('waiting', available);
  if (available) showPreview(selection);
}

// Keep the previous frame fully opaque until the replacement is decoded.
// An earlier choice may finish after the user has picked another one.
async function showPreview(next) {
  if (imagePath(next) !== imagePath(shown)) {
    const small = smallPreview.matches;
    const picture = renderImage(next);
    const img = picture.querySelector('img');
    img.alt = `${next.scene.querySelector('span').firstChild.textContent} in teams.rs, ${next.theme.ariaLabel} ${next.dark ? 'dark' : 'light'}.`;
    const decoded = await img.decode().then(() => true, () => false);
    if (next !== selection || (canvas.isConnected && !slowStart)) return;
    // Crossing the breakpoint can cancel the decode or finish it at the old size.
    if (small !== smallPreview.matches) return showPreview(next);
    if (!decoded) {
      if (!canvas.isConnected) {
        selection = shown;
        apply(shown);
        notice.textContent = 'Couldn’t load that view. Select it again to retry.';
      }
      return;
    }
    still.replaceChildren(picture);
    shown = next;
  }
  if (notice.textContent !== fallbackNotice) notice.textContent = fallbackNotice;
  apply(next);
}

function navigateDemo() {
  // Hand keyboard input to the selected scene unless the visitor moved
  // focus elsewhere while the demo was starting.
  if (document.activeElement === explore) canvas.focus({ preventScroll: true });
  demo.navigate(selection.scene.dataset.scene);
}

function loadDemo() {
  if (window.startTeamsDemo) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.src = 'teams-demo.js';
    const timeout = setTimeout(() => reject(new Error('Demo download timed out')), 45000);
    script.onload = () => {
      clearTimeout(timeout);
      resolve();
    };
    script.onerror = () => {
      clearTimeout(timeout);
      reject(new Error('Demo download failed'));
    };
    document.head.append(script);
  });
}

async function mountDemo() {
  let timeout;
  let initial;
  function finishWaiting() {
    clearTimeout(timeout);
    slowStart = false;
    still.classList.remove('waiting');
    sandbox.ariaBusy = 'false';
  }
  function syncSelection() {
    if (!demo) return;
    if (selection.theme !== initial.theme || selection.dark !== initial.dark) demo.appearance(selection.theme.dataset.theme, selection.dark);
    if (selection.scene !== initial.scene) navigateDemo();
  }
  function fallback(message) {
    finishWaiting();
    demoExpanded = false;
    videoExpanded = false;
    syncExpansion();
    demo?.close();
    demo?.free();
    demo = null;
    canvas.remove();
    document.querySelector('.opening a span').textContent = 'View previews';
    stage.ariaLabel = 'App previews';
    document.querySelector('[data-jump="agents"]').hidden = true;
    if (!selection.scene.hasAttribute('data-preview')) selection = { ...selection, scene: chat };
    filterExamples();
    expand.disabled = zoom.disabled = true;
    fallbackNotice = message;
    notice.textContent = message;
    showPreview(selection);
  }
  function presented(page, fullVideo = false) {
    if (!canvas.isConnected) return;
    bindLinkPress();
    if (sandbox.ariaBusy === 'true') {
      finishWaiting();
      if (selection !== initial) {
        // Let Rune finish drawing before handing it any choices made during startup.
        if (demo) queueMicrotask(syncSelection);
        return;
      }
    }
    if (fullVideo !== videoExpanded) {
      videoExpanded = fullVideo;
      syncExpansion();
      canvas.focus({ preventScroll: true });
    }
    const scene = scenes.find(button => button.dataset.scene === page);
    if (scene) selection = { ...selection, scene };
    apply(selection);
  }
  const graphicsError = () => fallback('The interactive demo couldn’t draw the window. You can still explore the previews.');
  canvas.addEventListener('runegpufallback', graphicsError, { once: true });
  try {
    await loadDemo();
    initial = selection;
    timeout = setTimeout(() => {
      slowStart = true;
      previewWhileStarting();
    }, 30000);
    const app = await window.startTeamsDemo(presented, initial.scene.dataset.scene, initial.theme.dataset.theme, initial.dark, sandbox.clientWidth);
    if (!canvas.isConnected) {
      app.close();
      app.free();
      return;
    }
    demo = app;
    bindLinkPress();
    resizeDemo();
    if (sandbox.ariaBusy === 'false') syncSelection();
  } catch (error) {
    console.error('Starting the Rune demo failed', error);
    fallback('The interactive demo couldn’t load. Explore the previews or reload the page to retry.');
  }
}

let linkPressBound = false;
function bindLinkPress() {
  if (linkPressBound) return;
  const a11y = sandbox.querySelector('[data-rune-a11y]');
  if (!a11y) return;
  linkPressBound = true;
  let active = null;
  let suppressClickUntil = 0;

  function forward(type, src, overrides = null) {
    const init = {
      pointerId: src.pointerId ?? 1,
      pointerType: src.pointerType ?? 'mouse',
      isPrimary: src.isPrimary ?? true,
      button: src.button ?? (type === 'pointermove' ? -1 : 0),
      buttons: src.buttons ?? 0,
      pressure: src.pressure ?? 0,
      clientX: src.clientX ?? 0,
      clientY: src.clientY ?? 0,
      screenX: src.screenX ?? 0,
      screenY: src.screenY ?? 0,
      shiftKey: !!src.shiftKey,
      ctrlKey: !!src.ctrlKey,
      altKey: !!src.altKey,
      metaKey: !!src.metaKey,
      bubbles: false,
      cancelable: true,
      ...overrides,
    };
    const event = new PointerEvent(type, init);
    if (typeof src.timeStamp === 'number' && Number.isFinite(src.timeStamp) && event.timeStamp !== src.timeStamp) {
      Object.defineProperty(event, 'timeStamp', { value: src.timeStamp });
    }
    const rect = canvas.getBoundingClientRect();
    Object.defineProperty(event, 'offsetX', { value: init.clientX - rect.left - (canvas.clientLeft || 0), configurable: true });
    Object.defineProperty(event, 'offsetY', { value: init.clientY - rect.top - (canvas.clientTop || 0), configurable: true });
    if (type === 'pointermove') {
      Object.defineProperty(event, 'getCoalescedEvents', { value: () => [event] });
    }
    canvas.dispatchEvent(event);
  }

  function restoreLink(press) {
    if (press.pointerEventsBefore !== null) {
      press.link.style.pointerEvents = press.pointerEventsBefore;
      press.pointerEventsBefore = null;
    }
  }

  a11y.addEventListener('pointerdown', event => {
    if (!canvas.isConnected || event.defaultPrevented || event.pointerType === 'touch') return;
    if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const link = event.target instanceof Element ? event.target.closest('a[href]') : null;
    if (!link || !a11y.contains(link) || link.getAttribute('aria-disabled') === 'true') return;
    if (!examples.hidden) showExamples(false);
    // Rune's web bridge defers plain primary pointerdown on armed a[href]
    // mirrors until >4px drag, so press-hold without dragging never reaches
    // Rune's pressed LinkPaint. Forward immediately and suppress the trailing
    // anchor click so Rune owns pressed paint, link activation, and drag.
    event.stopPropagation();
    suppressClickUntil = 0;
    active = {
      pointerId: event.pointerId,
      link,
      startX: event.clientX,
      startY: event.clientY,
      dragged: false,
      pointerEventsBefore: null,
    };
    forward('pointerdown', event);
  }, true);

  window.addEventListener('pointermove', event => {
    if (!canvas.isConnected || !active || event.pointerId !== active.pointerId) return;
    if (!active.dragged) {
      if (Math.hypot(event.clientX - active.startX, event.clientY - active.startY) <= 4) {
        if (event.target !== canvas) forward('pointermove', event, { button: -1 });
        return;
      }
      active.dragged = true;
      suppressClickUntil = performance.now() + 500;
      active.link.dispatchEvent(new PointerEvent('pointerleave', { bubbles: false }));
      if (active.link.style.pointerEvents !== 'none') {
        active.pointerEventsBefore = active.link.style.pointerEvents;
        active.link.style.pointerEvents = 'none';
      }
    }
    if (event.target !== canvas) forward('pointermove', event, { button: -1 });
  }, { capture: true, passive: true });

  function finish(type, event) {
    if (!canvas.isConnected || !active || event.pointerId !== active.pointerId) return;
    const press = active;
    active = null;
    restoreLink(press);
    suppressClickUntil = performance.now() + 500;
    if (event.target !== canvas) forward(type, event);
  }

  window.addEventListener('pointerup', event => finish('pointerup', event), { capture: true, passive: true });
  window.addEventListener('pointercancel', event => finish('pointercancel', event), { capture: true, passive: true });
  a11y.addEventListener('click', event => {
    if (suppressClickUntil > performance.now()) {
      suppressClickUntil = 0;
      event.preventDefault();
      event.stopPropagation();
    }
  }, true);
  window.addEventListener('blur', () => {
    if (!active) return;
    const press = active;
    active = null;
    restoreLink(press);
  });
}

// Keep the same canvas mounted on entry and exit. Fixed positioning also
// covers browsers where the Fullscreen API is unavailable or denied.
// The video borrows the same viewport. Closing it restores the user's demo size.
let demoExpanded = false;
let videoExpanded = false;
const stage = document.querySelector('.stage');
const outside = document.querySelectorAll('.ridge, main > :not(.hero), footer');
function resizeDemo() {
  demo?.resize(sandbox.clientWidth, stage.classList.contains('expanded'));
}
new ResizeObserver(resizeDemo).observe(sandbox);

function syncExpansion() {
  expand.hidden = videoExpanded;
  const value = demoExpanded || videoExpanded;
  if (stage.classList.contains('expanded') === value) return;
  if (value) root.style.setProperty('--hero-height', `${stage.parentElement.offsetHeight}px`);
  else root.style.removeProperty('--hero-height');
  stage.classList.toggle('expanded', value);
  root.toggleAttribute('data-expanded', value);
  resizeDemo();
  for (const element of outside) element.inert = value;
  expand.ariaExpanded = String(value);
  expand.title = expand.ariaLabel = value ? 'Exit fullscreen' : 'Expand demo';
  if (!value) {
    if (ownsFullscreen && document.fullscreenElement === root) document.exitFullscreen().catch(console.error);
    return;
  }
  if (document.fullscreenEnabled && !document.fullscreenElement) {
    // Rune mounts its IME textarea under body, outside the canvas container.
    ownsFullscreen = true;
    root.requestFullscreen().catch(() => {
      ownsFullscreen = false;
      // The window already fills the viewport in embedded browsers.
    });
  }
}

function toggleDemo() {
  if (videoExpanded) return;
  showExamples(false);
  demoExpanded = !demoExpanded;
  syncExpansion();
  if (!demoExpanded) expand.focus({ preventScroll: true });
}

zoom.disabled = false;
zoom.addEventListener('click', toggleDemo);
document.querySelector('.titlebar').addEventListener('dblclick', toggleDemo);
expand.addEventListener('click', toggleDemo);
// Rune handles the tap on pointerup. After the player shrinks, a browser's
// synthetic click can hit the demo's expand button at the same coordinates.
canvas.addEventListener('touchend', event => {
  if (videoExpanded && event.cancelable) event.preventDefault();
}, { passive: false });
document.addEventListener('fullscreenchange', () => {
  if (!ownsFullscreen) return;
  if (document.fullscreenElement !== root) {
    ownsFullscreen = false;
    if (videoExpanded) demo?.exit_video();
    else if (demoExpanded) toggleDemo();
  } else if (!stage.classList.contains('expanded')) {
    document.exitFullscreen().catch(console.error);
  }
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && demoExpanded && !videoExpanded) {
    event.preventDefault();
    event.stopPropagation();
    toggleDemo();
  }
}, true);

systemDark.addEventListener('change', () => {
  if (followSystem) choose({ dark: systemDark.matches });
});
mode.addEventListener('click', () => {
  followSystem = false;
  choose({ dark: !selection.dark });
});

function filterExamples() {
  const terms = searchExamples.value.toLowerCase().trim().split(/\s+/);
  scenes.forEach((scene, index) => {
    scene.hidden = (!canvas.isConnected && !scene.hasAttribute('data-preview')) || !terms.every(term => featureText[index].includes(term));
  });
  for (const section of exampleList.querySelectorAll('section')) {
    section.hidden = !section.querySelector('button:not([hidden])');
  }
  document.querySelector('#no-results').hidden = scenes.some(scene => !scene.hidden);
  exampleList.scrollTop = 0;
}

function showExamples(open) {
  explore.ariaExpanded = String(open);
  examples.hidden = !open;
  if (!open) return;
  if (explore.getBoundingClientRect().top < Math.min(390, innerHeight * .65)) {
    explore.scrollIntoView({ block: 'end', behavior: 'instant' });
  }
  examples.style.setProperty('--menu-room', Math.max(160, explore.getBoundingClientRect().top - 14) + 'px');
  searchExamples.value = '';
  filterExamples();
  if (matchMedia('(pointer: fine)').matches) searchExamples.focus({ preventScroll: true });
}
searchExamples.addEventListener('input', filterExamples);
searchExamples.addEventListener('keydown', event => {
  const first = scenes.find(scene => !scene.hidden);
  if (first && (event.key === 'ArrowDown' || event.key === 'Enter')) {
    event.preventDefault();
    if (event.key === 'Enter') first.click();
    else first.focus();
  }
});
explore.addEventListener('click', () => showExamples(examples.hidden));
document.addEventListener('pointerdown', event => {
  if (!examples.hidden && !event.target.closest('.explore')) showExamples(false);
});
document.addEventListener('focusin', event => {
  if (!examples.hidden && !event.target.closest('.explore')) showExamples(false);
});
examples.addEventListener('keydown', event => {
  if (event.key === 'Escape') {
    event.preventDefault();
    showExamples(false);
    explore.focus({ preventScroll: true });
  }
});
function showDemo(scene) {
  document.querySelector('.recap audio').pause();
  if (scene) choose({ scene });
  const bounds = stage.getBoundingClientRect();
  if (bounds.top < 0 || bounds.bottom > innerHeight) stage.scrollIntoView({ block: 'center' });
}

for (const scene of scenes) {
  scene.addEventListener('click', () => {
    showExamples(false);
    explore.focus({ preventScroll: true });
    showDemo(scene);
  });
}
for (const theme of themes) {
  theme.title = theme.ariaLabel;
  theme.addEventListener('click', () => choose({ theme }));
}
for (const buttons of [scenes, themes, swatches]) {
  buttons.forEach(button => {
    button.addEventListener('keydown', event => {
      const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -1, ArrowDown: 1 }[event.key];
      if (!step) return;
      event.preventDefault();
      const visible = buttons.filter(item => !item.hidden);
      const next = visible[(visible.indexOf(button) + step + visible.length) % visible.length];
      next.focus();
      if (buttons !== scenes) next.click();
    });
  });
}

for (const button of document.querySelectorAll('[data-jump], #see-theme')) {
  button.addEventListener('click', () => {
    const scene = scenes.find(scene => scene.dataset.scene === button.dataset.jump);
    if (button.dataset.jump === 'recording' && !canvas.isConnected) {
      document.querySelector('.recap').scrollIntoView({ block: 'center' });
      document.querySelector('.listen').focus({ preventScroll: true });
      return;
    }
    showDemo(scene);
    (canvas.isConnected ? canvas : explore).focus({ preventScroll: true });
  });
}

for (const trigger of document.querySelectorAll('[data-open]')) {
  trigger.addEventListener('click', () => {
    trigger.closest('dialog')?.close();
    document.getElementById(trigger.dataset.open).showModal();
  });
}
for (const dialog of document.querySelectorAll('dialog')) {
  dialog.addEventListener('click', event => {
    if (event.target !== dialog) return;
    const { left, right, top, bottom } = dialog.getBoundingClientRect();
    if (event.clientX < left || event.clientX > right || event.clientY < top || event.clientY > bottom) dialog.close();
  });
}

function bindCopy(button, getText) {
  const label = button.querySelector('span') || button;
  const original = label.textContent;
  let timer;
  function reset() {
    clearTimeout(timer);
    label.textContent = original;
    delete button.dataset.copied;
  }
  button.addEventListener('click', async () => {
    reset();
    const pre = getText();
    try {
      await navigator.clipboard.writeText(pre.textContent);
      if (pre !== getText()) return;
      button.dataset.copied = '';
      label.textContent = 'Copied';
      timer = setTimeout(reset, 2400);
    } catch {
      if (pre !== getText()) return;
      pre.hidden = false;
      pre.focus();
      window.getSelection().selectAllChildren(pre);
      label.textContent = 'Copy the selected text manually';
    }
  });
  return reset;
}

bindCopy(document.querySelector('#instructions'), () => document.querySelector('#prompt'));
const build = document.querySelector('#build');
const platforms = [...build.querySelectorAll('.choices button')];
const resetCopy = bindCopy(build.querySelector('.copy'), () => build.querySelector('div:not([hidden]) > pre'));
for (const platform of platforms) {
  platform.addEventListener('click', () => {
    for (const item of platforms) {
      item.ariaPressed = String(item === platform);
      document.getElementById(item.getAttribute('aria-controls')).hidden = item !== platform;
    }
    resetCopy();
  });
}

mountDemo();
