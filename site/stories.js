(() => {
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

  // Highlights from the same October work week as Rune's cal_scenes.
  const schedule = [
    [['9:00', 'Standup'], ['10:00', 'Design review'], ['10:30', 'Roadmap sync']],
    [['14:00', 'Release train'], ['16:00', 'Deploy window']],
    [['9:00', 'Standup'], ['10:00', 'Pairing'], ['13:00', 'Customer call']],
    [['All day', 'Offsite'], ['15:00', 'Planning']],
    [['All day', 'Offsite'], ['16:00', 'Demo day']],
  ];
  const days = [...document.querySelectorAll('.days button')];
  const agenda = document.querySelector('.agenda');
  function showDay(index) {
    days.forEach((day, i) => {
      day.ariaPressed = String(i === index);
    });
    agenda.replaceChildren(...schedule[index].map(([when, name]) => {
      const line = document.createElement('div');
      const time = document.createElement('span');
      time.textContent = when;
      line.append(time, name);
      return line;
    }));
  }
  days.forEach((day, i) => day.addEventListener('click', () => showDay(i)));
  showDay(days.findIndex(day => day.ariaPressed === 'true'));
})();

// The sample is a local, synthetic recording. The waveform is its amplitude
// envelope and the cue times are the actual starts of the three voices.
(() => {
  const clip = document.querySelector('.recap audio');
  const listen = document.querySelector('.listen');
  const waveform = document.querySelector('.waveform');
  const position = waveform.querySelector('input');
  const elapsed = document.querySelector('.elapsed');
  const cues = [...document.querySelectorAll('[data-start]')];
  const note = document.querySelector('.sample');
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

// Summaries of stories/linux.json in chart order, rounded for display.
(() => {
  function resources({ ram, cpu, gpu, vram, wakes }) {
    return [
      ['RAM', 'Private memory used by each app', ' MiB', ram],
      ['CPU', 'Average CPU use as a share of one core', '%', cpu],
      ['GPU', 'Time the GPU’s 3D engine spent rendering', '%', gpu],
      ['VRAM', 'Dedicated video memory', ' MiB', vram],
      ['Wakes', 'Thread context switches per second', '/s', wakes],
    ];
  }

  const workloads = {
    'At idle': [
      ...resources({
        ram: [74.2, 886.3, 1132.5],
        cpu: [0.05, 0.53, 0.15],
        gpu: [0.013, 0.025, 0],
        vram: [60.7, 52.5, 79.1],
        wakes: [9.4, 75.9, 11.3],
      }),
      ['2 hr', 'RAM after two hours and change since start', ' MiB', [74.9, 816.7, 1197.1], ['+0.9', '−70.5', '+68.1']],
    ],
    'In chat': [
      ['Launch', 'From launch to a message and composer', ' s', [1.74, 7.47, 5.25]],
      ['Switch', 'From clicking a chat to seeing its messages', ' ms', [421, 350, 347]],
      ['Typing', 'From pressing a key to seeing the letter', ' ms', [6.4, 20.8, 15.1]],
      ['Scroll', 'From a wheel step to the first visible movement', ' ms', [95.1, 39.5, 39.9]],
      ['Gaps', '95th percentile gap between scroll updates', ' ms', [18.3, 23.4, 23.5]],
    ],
    'Video call': resources({
      ram: [111.5, 976.5, 1270.5],
      cpu: [31.51, 45.2, 36.59],
      gpu: [1.989, 0.644, 0.601],
      vram: [107.2, 64.7, 61.6],
      wakes: [2292.6, 4776.6, 3329.7],
    }),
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
