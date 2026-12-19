(() => {
  if (!window.AudioContext) return;
  const sound = document.querySelector('#sound');
  const quiet = document.querySelector('#quiet');
  const chip = document.querySelector('#concert');
  const circuit = chip.parentElement;
  const clip = document.querySelector('.recap audio');
  const show = createConcert(circuit);
  const media = document.querySelectorAll('[data-scene="video"], [data-scene="recording"]');
  let context, score, suspend;
  let playing = null;
  let enabled = false;
  let headerVisible = true;
  let demoVisible = true;
  let held, preview;

  function sync() {
    quiet.hidden = !enabled || headerVisible || root.hasAttribute('data-expanded');
    const recording = demoVisible && [...media].some(button => button.ariaPressed === 'true');
    const blocked = recording || !clip.paused || document.hidden || root.hasAttribute('data-expanded');
    let next = null;
    if (!blocked && enabled) next = 'sky';
    if (!blocked && held != null) next = 'concert';
    if (next === playing) return;
    clearTimeout(suspend);
    if (playing === 'concert') show.stop();
    playing = next;
    sound.classList.toggle('playing', !!next);
    if (!next) {
      if (!score) return;
      score.stop();
      score.fade(false);
      suspend = setTimeout(() => context.suspend(), 220);
      return;
    }
    if (!context) {
      try {
        context = new AudioContext();
        score = createScore(context);
      } catch (error) {
        console.warn('Site audio is unavailable in this browser', error);
        context?.close();
        sound.hidden = chip.hidden = true;
        toggle(false);
        return;
      }
    }
    context.resume().catch(error => {
      console.warn('Could not resume site audio', error);
      toggle(false);
    });
    score.fade(true);
    score.play(next === 'concert');
    if (next === 'concert') show.start(score.beats);
  }

  function toggle(on) {
    enabled = on;
    sound.ariaPressed = String(on);
    sound.title = (on ? 'Mute' : 'Turn on') + ' music and sound effects';
    sound.querySelector('.sound-label').textContent = on ? 'Sound on' : 'Sound off';
    if (!on) return release();
    sync();
    if (playing === 'sky') score.phrase(tunes[selection.theme.dataset.theme], .07);
  }

  sound.hidden = chip.hidden = false;
  sound.onclick = () => toggle(!enabled);
  quiet.onclick = () => toggle(false);
  new IntersectionObserver(([entry]) => {
    headerVisible = entry.isIntersecting;
    sync();
  }).observe(sound);
  new IntersectionObserver(([entry]) => {
    demoVisible = entry.isIntersecting;
    sync();
  }).observe(document.querySelector('.window'));
  const observer = new MutationObserver(sync);
  for (const button of media) observer.observe(button, { attributeFilter: ['aria-pressed'] });
  observer.observe(root, { attributeFilter: ['data-expanded'] });
  clip.addEventListener('play', sync);
  clip.addEventListener('pause', sync);

  // Like the sample recording, holding the chip is an explicit, temporary
  // playback request. Releasing it restores the previous sound setting.
  function begin(source) {
    if (held != null || !clip.paused) return;
    held = source;
    sync();
  }
  function release() {
    clearTimeout(preview);
    held = null;
    sync();
  }
  chip.addEventListener('pointerdown', event => {
    if (event.button !== 0 || !event.isPrimary) return;
    chip.setPointerCapture(event.pointerId);
    begin(event.pointerId);
  });
  chip.addEventListener('lostpointercapture', event => {
    if (held === event.pointerId) release();
  });
  chip.addEventListener('contextmenu', event => event.preventDefault());
  // Assistive technology can activate the button without a key or pointer.
  chip.addEventListener('click', event => {
    if (event.detail) return;
    if (held === 'preview') return release();
    if (held != null) return;
    begin('preview');
    preview = setTimeout(release, 8000);
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && held != null) return release();
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const press = event.target === chip && [' ', 'Enter'].includes(event.key);
    if (!press && event.key !== 'ArrowRight') return;
    if (event.target.closest?.('input, textarea, select, dialog, [contenteditable], #sandbox, #examples')) return;
    const bounds = circuit.getBoundingClientRect();
    if (bounds.top > innerHeight - 50 || bounds.bottom < 50) return;
    event.preventDefault();
    if (!event.repeat) begin(event.key);
  });
  document.addEventListener('keyup', event => {
    if (event.key === held) release();
  });
  new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) release();
  }).observe(circuit);
  window.addEventListener('blur', release);
  document.addEventListener('visibilitychange', release);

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
  const desk = document.querySelector('.keys');
  desk.addEventListener('shortcut', event => {
    if (playing === 'sky') score.phrase([notes[event.detail], notes[event.detail] + 12], .082, .069);
  });
  let lastImpact = 0;
  desk.addEventListener('impact', ({ detail }) => {
    if (playing !== 'sky' || context.currentTime - lastImpact < .074) return;
    lastImpact = context.currentTime;
    const x = Math.max(0, Math.min(1, detail.x));
    score.pop(notes[Math.round(x * (notes.length - 1))] - 12, Math.min(1, detail.impulse * .48), x - .5);
  });

  let lastString, lastPluck = 0;
  const mesh = document.querySelector('.signal');
  mesh.addEventListener('pointermove', event => {
    if (playing !== 'sky' || !event.isPrimary || context.currentTime - lastPluck < .083) return;
    const bounds = mesh.getBoundingClientRect();
    const index = Math.floor((event.clientX - bounds.left) / bounds.width * notes.length);
    if (index === lastString || !notes[index]) return;
    lastPluck = context.currentTime;
    lastString = index;
    score.phrase([notes[index]], .054, 0, (index - 4) * .17);
  });
  mesh.addEventListener('pointerleave', () => { lastString = null; });

  document.addEventListener('click', event => {
    if (playing !== 'sky') return;
    const button = event.target.closest('button, summary, h1 a');
    if (!button) return;
    if (button.matches('.orb, .swatches button')) score.phrase(tunes[selection.theme.dataset.theme]);
    else if (button === mode) score.phrase(selection.dark ? [81, 76, 69] : [69, 76, 81], .078, .105);
    else if (button.matches('.folder')) { score.rustle(); score.pop(65, .6); }
    else if (button.matches('.days button')) score.pop(notes[Array.from(button.parentElement.children).indexOf(button)]);
    else if (button.matches('#instructions, .copy, [data-open]')) score.phrase([69, 74, 78], .084, .06);
    else if (button.matches('h1 a, #reset')) score.phrase([86, 81, 78, 74, 69], .075, .052);
    else if (button.matches('#explore, summary, [data-jump], [data-scene], .choices button, dialog form button')) score.pop(66, .69);
  });
  document.querySelector('#benchmarks').addEventListener('change', event => {
    if (playing !== 'sky') return;
    const choices = [...event.target.closest('[role=radiogroup]').querySelectorAll('input')];
    const index = choices.indexOf(event.target);
    score.phrase([notes[index], notes[index + 2]], .071, .056);
  });
})();
