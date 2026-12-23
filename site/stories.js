(() => {
  if (/Mac|iPhone|iPad/.test(navigator.platform)) document.querySelector('#stash kbd').textContent = '⌘S';
  const folder = document.querySelector('.folder');
  const letters = [...folder.querySelectorAll('.letter')];
  let current = letters.length - 1;
  function showLetter() {
    letters.forEach((letter, i) => letter.classList.toggle('front', i === current));
    folder.setAttribute('aria-description', letters[current].textContent.trim());
  }
  showLetter();
  folder.addEventListener('click', () => {
    current = (current + 1) % letters.length;
    showLetter();
  });
})();

// The sample is a local, synthetic recording. The waveform is its amplitude
// envelope and the cue times are the actual starts of the three voices.
(() => {
  const clip = document.querySelector('.recap audio');
  const listen = document.querySelector('.listen');
  const waveform = document.querySelector('.waveform');
  const position = waveform.querySelector('input');
  const elapsed = document.querySelector('.elapsed');
  const speed = document.querySelector('.timing select');
  const cues = [...document.querySelectorAll('[data-start]')];
  const note = document.querySelector('.recap .sample');
  const caption = note.textContent;
  clip.controls = false;

  function moveCursor() {
    const seconds = clip.currentTime;
    position.value = String(seconds);
    waveform.style.setProperty('--position', 100 * seconds / position.max + '%');
  }
  function update() {
    moveCursor();
    const seconds = clip.currentTime;
    const current = cues.findLast(cue => Number(cue.dataset.start) <= seconds);
    for (const cue of cues) cue.setAttribute('aria-current', String(cue === current));
    elapsed.value = '0:' + String(Math.floor(seconds)).padStart(2, '0');
    position.setAttribute('aria-valuetext', elapsed.value);
  }

  // Audio timeupdate events are too sparse for a smooth playhead.
  let frame;
  function followPlayback() {
    moveCursor();
    frame = requestAnimationFrame(followPlayback);
  }

  async function play() {
    try {
      await clip.play();
      note.textContent = caption;
    } catch (error) {
      if (error.name === 'AbortError') return;
      note.textContent = 'Audio couldn’t play. Read the transcript or press play to retry.';
    }
  }
  listen.addEventListener('click', () => clip.paused ? play() : clip.pause());
  speed.addEventListener('change', () => {
    clip.defaultPlaybackRate = Number(speed.value);
    clip.playbackRate = clip.defaultPlaybackRate;
  });
  for (const cue of cues) {
    cue.disabled = false;
    cue.addEventListener('click', () => {
      clip.currentTime = Number(cue.dataset.start);
      play();
    });
  }
  clip.addEventListener('loadedmetadata', () => {
    position.max = String(clip.duration);
    update();
  });
  position.addEventListener('input', () => {
    clip.currentTime = position.valueAsNumber;
    update();
  });
  clip.addEventListener('timeupdate', update);
  clip.addEventListener('play', () => {
    followPlayback();
    listen.ariaLabel = 'Pause sample recording';
    listen.classList.add('playing');
  });
  clip.addEventListener('pause', () => {
    cancelAnimationFrame(frame);
    listen.ariaLabel = 'Play sample recording';
    listen.classList.remove('playing');
  });
  new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) clip.pause();
  }).observe(document.querySelector('.recap'));
  update();
})();

// The chart uses the client order in scripts/bench-site.mjs.
(() => {
  function resources({ ram, cpu, gpu, vram, wakes }) {
    return [
      ['RAM', 'Resident memory with shared pages split across processes (PSS)', ' MiB', ram],
      ['CPU', 'Average CPU use as a share of one core', '%', cpu],
      ['3D', 'GPU 3D engine busy time, excluding video engines', '%', gpu],
      ['VRAM', 'Dedicated video memory', ' MiB', vram],
      ['Switches', 'Thread context switches per second', '/s', wakes],
    ];
  }

  const data = linuxReadings;
  const changes = data.change.map(n => n.toLocaleString('en-US', { signDisplay: 'exceptZero' }));
  const workloads = {
    'Idle': [
      ...resources(data.idle),
      ['2 hr', 'RAM (PSS) after two hours and change since start', ' MiB', data.after, changes],
    ],
    'Chat': [
      ['Launch', 'From launch to a message and composer', ' s', data.launch],
      ['Switch', 'From reopening a chat to seeing its messages', ' ms', data.switch],
      ['Typing', 'From pressing a key to seeing the letter', ' ms', data.typing],
      ['Scroll', 'From a wheel step to the first visible movement', ' ms', data.wheel],
      ['Gaps', '95th percentile wait for a visible scroll update', ' ms', data.gaps],
    ],
    'Scrolling': resources(data.scrolling),
    'Video call': resources(data.call),
  };
  const chart = document.querySelector('.readings');
  const rows = chart.querySelectorAll('.meter');
  const metricGroup = document.querySelector('.metrics');

  function choices(group, name, labels, select) {
    group.replaceChildren(...labels.map((text, i) => {
      const label = document.createElement('label');
      const radio = document.createElement('input');
      radio.type = 'radio';
      radio.name = name;
      radio.value = text;
      radio.checked = i === 0;
      radio.addEventListener('change', () => select(i));
      label.append(radio, text);
      return label;
    }));
    select(0);
  }

  const activities = Object.keys(workloads);
  choices(document.querySelector('.workloads'), 'activity', activities, index => {
    const metrics = workloads[activities[index]];
    document.querySelector('.call-layout').hidden = activities[index] !== 'Video call';
    choices(metricGroup, 'metric', metrics.map(([label]) => label), selected => {
      const [, caption, unit, values, changes] = metrics[selected];
      chart.querySelector('figcaption').textContent = caption;
      const max = Math.max(...values);
      rows.forEach((row, i) => {
        const reading = row.querySelector('span');
        reading.textContent = values[i].toLocaleString('en-US') + unit;
        if (changes) {
          const difference = document.createElement('small');
          difference.textContent = ' (' + changes[i] + ')';
          reading.append(difference);
        }
        row.style.setProperty('--fraction', max ? values[i] / max : 0);
      });
    });
  });
  chart.hidden = false;
})();

// Replay the same warm launch medians as Chat → Launch on a shared clock.
(() => {
  const times = linuxReadings.launch;
  const longest = Math.max(...times);
  const launch = document.querySelector('.launch');
  const dials = launch.querySelectorAll('.dial');
  const replay = launch.querySelector('button');
  const label = replay.querySelector('span');
  const idleLabel = label.textContent;
  let frame;

  function draw(elapsed) {
    dials.forEach((dial, i) => {
      const seconds = Math.min(elapsed, times[i]);
      dial.style.setProperty('--arc', 270 * seconds / longest + 'deg');
      dial.textContent = seconds.toFixed(2) + ' s';
    });
  }

  function finish() {
    cancelAnimationFrame(frame);
    frame = null;
    label.textContent = idleLabel;
    draw(longest);
  }

  replay.addEventListener('click', () => {
    if (frame != null) return finish();
    const start = performance.now();
    label.textContent = 'Show results';
    function tick(now) {
      const elapsed = Math.max(0, now - start) * 5 / 1000;
      if (elapsed >= longest || root.hasAttribute('data-paused')) return finish();
      draw(elapsed);
      frame = requestAnimationFrame(tick);
    }
    tick(start);
  });
  new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting && frame != null) finish();
  }).observe(launch);
  dials.forEach((dial, i) => {
    dial.role = 'img';
    dial.ariaLabel = times[i].toFixed(2) + ' seconds';
  });
  draw(longest);
  launch.hidden = false;
})();
