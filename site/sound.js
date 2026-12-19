(() => {
  if (!window.AudioContext) return;
  const sound = document.querySelector('#sound');
  const chip = document.querySelector('#concert');
  const circuit = chip.parentElement;
  const show = createConcert(circuit);
  const clip = document.querySelector('.recap audio');
  const media = document.querySelectorAll('[data-scene="video"], [data-scene="recording"]');
  let demoVisible = true;
  let context, score, suspend;
  let held, holdTimer, preview;
  let muted = reducedMotion.matches;
  try {
    const saved = localStorage.getItem('teams.rs:muted');
    if (saved !== null) muted = saved === 'true';
  } catch { /* Storage is optional. */ }

  function blocked() {
    return document.hidden || !document.hasFocus() || root.hasAttribute('data-expanded') || !clip.paused ||
      (demoVisible && [...media].some(button => button.ariaPressed === 'true'));
  }

  // Create the instruments on the first playable interaction.
  function wake() {
    if (muted || blocked()) return;
    if (!context) {
      try {
        context = new AudioContext();
        score = createScore(context);
      } catch (error) {
        console.warn('Site audio is unavailable in this browser', error);
        context?.close();
        context = null;
        muted = true;
        sound.hidden = chip.hidden = true;
        return;
      }
    }
    clearTimeout(suspend);
    if (context.state !== 'running') {
      context.resume().catch(error => console.warn('Could not resume site audio', error));
    }
    return score;
  }

  function rest() {
    // Let the last chime and its reverb decay before sleeping.
    clearTimeout(suspend);
    if (context) suspend = setTimeout(() => context.suspend(), 2400);
  }

  function effect() {
    if (held != null || !wake()) return;
    rest();
    return score;
  }

  function release() {
    if (held == null) return;
    clearTimeout(holdTimer);
    clearTimeout(preview);
    held = null;
    show.stop();
    score?.stop();
    rest();
  }

  function silence() {
    release();
    if (!context) return;
    // Discard queued notes too, so unmuting can't replay a half-finished cue.
    const old = context;
    clearTimeout(suspend);
    score.fadeOut();
    setTimeout(() => old.close(), 130);
    context = score = null;
  }

  function updateButton() {
    sound.ariaPressed = String(!muted);
    sound.title = muted ? 'Unmute site sounds' : 'Mute site sounds';
    chip.ariaLabel = muted ? 'Hold for a light show' : 'Hold to play music';
  }
  updateButton();
  sound.hidden = chip.hidden = false;
  sound.onclick = () => {
    muted = !muted;
    if (muted) silence();
    updateButton();
    try {
      localStorage.setItem('teams.rs:muted', String(muted));
    } catch { /* Keep the choice for this page when storage is disabled. */ }
  };

  function checkMedia() {
    if (blocked()) silence();
  }
  new IntersectionObserver(([entry]) => {
    demoVisible = entry.isIntersecting;
    checkMedia();
  }).observe(document.querySelector('.window'));
  const observer = new MutationObserver(checkMedia);
  for (const button of media) observer.observe(button, { attributeFilter: ['aria-pressed'] });
  observer.observe(root, { attributeFilter: ['data-expanded'] });
  clip.addEventListener('play', silence);
  window.addEventListener('blur', silence);
  window.addEventListener('pagehide', silence);
  document.addEventListener('visibilitychange', checkMedia);

  // A tap plays a couple of notes. Hold the same control to bring in the band.
  function begin(source) {
    if (held != null || blocked()) return;
    const band = wake();
    held = source;
    holdTimer = setTimeout(() => {
      holdTimer = null;
      const start = performance.now();
      band?.play();
      show.start(band ? band.beats : () => (performance.now() - start) * concertBpm / 60000);
    }, 380);
    return band;
  }
  chip.addEventListener('pointerdown', event => {
    if (event.button !== 0 || !event.isPrimary) return;
    chip.setPointerCapture(event.pointerId);
    begin(event.pointerId);
  });
  // Wait for a completed tap. Scrolling cancels the pointer instead.
  chip.addEventListener('pointerup', event => {
    if (held === event.pointerId && holdTimer != null) score?.phrase([66, 78], .08, .09);
  });
  chip.addEventListener('lostpointercapture', event => {
    if (held === event.pointerId) release();
  });
  chip.addEventListener('contextmenu', event => event.preventDefault());
  // Assistive technology can activate the button without a key or pointer.
  chip.addEventListener('click', event => {
    if (event.detail) return;
    if (held === 'preview') return release();
    if (held != null || blocked()) return;
    begin('preview')?.phrase([66, 78], .08, .09);
    preview = setTimeout(release, 8000);
  });
  const activities = [...document.querySelectorAll('.workloads input')];
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && held != null) return release();
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const press = event.target === chip && [' ', 'Enter'].includes(event.key);
    const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!press && !step) return;
    if (event.target.closest?.('input, textarea, select, dialog, [contenteditable], #sandbox, #examples')) return;
    const bounds = circuit.getBoundingClientRect();
    if (bounds.top > innerHeight - 50 || bounds.bottom < 50) return;
    event.preventDefault();
    if (event.repeat || held != null) return;
    if (press) return begin(event.key)?.phrase([66, 78], .08, .09);
    const index = activities.findIndex(input => input.checked);
    activities[(index + step + activities.length) % activities.length].click();
    begin(event.key);
  });
  document.addEventListener('keyup', event => {
    if (event.key === held) release();
  });
  new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) release();
  }).observe(circuit);

  // Each palette has a little call sign. The six orbs and the illustrated
  // prints play the same notes, including when selected with the arrow keys.
  const tunes = {
    opencode: [62, 69, 76, 78],
    't3-chat': [78, 81, 86, 81, 83],
    grove: [59, 66, 69, 74],
    ocean: [81, 76, 74, 69, 76],
    ember: [66, 69, 71, 78],
    iris: [86, 81, 83, 78, 74],
  };
  const notes = [62, 66, 69, 71, 74, 76, 78, 81, 86];
  // Sweep across a whole row to play a scale. Simply entering it is silent.
  for (const row of [themes, swatches]) {
    let previous;
    const group = row[0].parentElement;
    group.addEventListener('pointermove', event => {
      if (event.pointerType !== 'mouse' || !navigator.userActivation?.hasBeenActive) return;
      const index = row.indexOf(event.target.closest('button'));
      if (index < 0 || index === previous) return;
      if (previous != null) effect()?.pop(notes[index] + 12, .32);
      previous = index;
    });
    group.addEventListener('pointerleave', () => { previous = null; });
  }

  const desk = document.querySelector('.keys');
  desk.addEventListener('shortcut', event => {
    const key = notes[event.detail];
    effect()?.phrase([key, key + 12], .082, .069);
  });
  let lastImpact = -Infinity;
  desk.addEventListener('impact', ({ detail }) => {
    const now = performance.now();
    if (now - lastImpact < 74) return;
    lastImpact = now;
    const x = Math.max(0, Math.min(1, detail.x));
    effect()?.pop(notes[Math.round(x * (notes.length - 1))] - 12, Math.min(1, detail.impulse * .48), x - .5);
  });

  // Moving over the signal plucks it like a harp. Wait for a real gesture
  // before playing hover sounds so the browser never queues them on load.
  let lastString, lastPluck = -Infinity;
  const mesh = document.querySelector('.signal');
  function pluck(event) {
    if (!event.isPrimary || event.timeStamp - lastPluck < 83) return;
    if (event.type === 'pointermove') {
      if (!navigator.userActivation?.hasBeenActive) return;
      if (event.pointerType === 'touch' && Math.abs(event.movementY) >= Math.abs(event.movementX)) return;
    }
    const bounds = mesh.getBoundingClientRect();
    const index = Math.floor((event.clientX - bounds.left) / bounds.width * notes.length);
    if (index === lastString || !notes[index]) return;
    lastPluck = event.timeStamp;
    lastString = index;
    effect()?.phrase([notes[index]], .054, 0, (index - 4) * .17);
  }
  mesh.addEventListener('pointermove', pluck);
  mesh.addEventListener('pointerup', pluck);
  mesh.addEventListener('pointerleave', () => { lastString = null; });

  document.addEventListener('click', event => {
    const button = event.target.closest?.('button, h1 a');
    if (!button) return;
    if (button.matches('.orb, .swatches button')) effect()?.phrase(tunes[selection.theme.dataset.theme]);
    else if (button === mode) effect()?.phrase(selection.dark ? [81, 76, 69] : [69, 76, 81], .078, .105);
    else if (button.matches('.folder')) {
      const paper = effect();
      paper?.rustle();
      paper?.pop(65, .6);
    } else if (button.matches('.days button')) effect()?.pop(notes[Array.from(button.parentElement.children).indexOf(button)]);
    else if (button.matches('#instructions, .copy')) effect()?.phrase([69, 74, 78], .084, .06);
    else if (button.matches('h1 a, #reset')) effect()?.phrase([86, 81, 78, 74, 69], .075, .052);
    else if (button.matches('#explore, [data-jump], [data-scene], .choices button')) effect()?.pop(66, .55);
  });
  document.querySelector('#benchmarks').addEventListener('change', event => {
    const choices = [...event.target.closest('[role=radiogroup]').querySelectorAll('input')];
    const index = choices.indexOf(event.target);
    effect()?.phrase([notes[index], notes[index + 2]], .071, .056);
  });
})();
