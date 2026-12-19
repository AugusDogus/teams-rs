// An original eight-bar score. The same instruments play the page, the
// slower mountain theme and the arrangement that builds under the chip.
function createScore(context) {
  const mix = context.createGain();
  const room = context.createConvolver();
  const wet = context.createGain();
  const limit = context.createDynamicsCompressor();
  limit.threshold.value = -12;
  limit.knee.value = 10;
  limit.ratio.value = 5;
  limit.attack.value = .004;
  limit.release.value = .16;
  mix.connect(limit).connect(context.destination);
  wet.gain.value = .34;
  room.connect(wet).connect(mix);

  // A short stereo tail made from decaying noise, no impulse file to load.
  function noise(channels, seconds, decay) {
    const buffer = context.createBuffer(channels, context.sampleRate * seconds, context.sampleRate);
    for (let c = 0; c < channels; c++) {
      const samples = buffer.getChannelData(c);
      for (let i = 0; i < samples.length; i++) {
        samples[i] = (2 * Math.random() - 1) * (1 - i / samples.length) ** decay;
      }
    }
    return buffer;
  }
  room.buffer = noise(2, 1.65, 3);
  const air = noise(1, 2, 0);

  function wave(...partials) {
    return context.createPeriodicWave(new Float32Array(partials.length + 1), new Float32Array([0, ...partials]));
  }
  const felt = wave(1, .24, .1, .06, .018);
  const glass = wave(1, .07, .14, .015, .04, .02);
  const reed = wave(1, .52, .36, .19, .12, .09, .07, .035);
  const bass = wave(1, .31, .07, .025);

  function bus() {
    const output = context.createGain();
    output.connect(mix);
    output.connect(room);
    return output;
  }
  const effects = bus();

  function envelope(source, output, at, level, attack, length, pan, hold = 0) {
    const amp = context.createGain();
    amp.gain.setValueAtTime(0, at);
    amp.gain.linearRampToValueAtTime(level, at + attack);
    if (hold) amp.gain.linearRampToValueAtTime(level * .56, at + attack + hold);
    amp.gain.exponentialRampToValueAtTime(.00005, at + length);
    const position = context.createStereoPanner();
    position.pan.value = pan;
    source.connect(amp).connect(position).connect(output);
  }

  function tone(output, shape, note, at, level, length, { pan = 0, attack = .006, bend = 0, hold = 0 } = {}) {
    const osc = context.createOscillator();
    if (shape) osc.setPeriodicWave(shape);
    const pitch = 440 * 2 ** ((note - 69) / 12);
    osc.frequency.setValueAtTime(pitch * 2 ** (bend / 12), at);
    if (bend) osc.frequency.exponentialRampToValueAtTime(pitch, at + Math.min(.11, length * .6));
    envelope(osc, output, at, level, attack, length, pan, hold);
    osc.start(at);
    osc.stop(at + length);
  }

  function brush(output, at, hz, level, length, pan, attack = .002) {
    const source = context.createBufferSource();
    source.buffer = air;
    const filter = context.createBiquadFilter();
    filter.type = 'bandpass';
    filter.frequency.value = hz;
    filter.Q.value = .85;
    source.connect(filter);
    envelope(filter, output, at, level, attack, length, pan);
    source.start(at, Math.random() * .25, length);
  }

  function chime(output, note, at, level, pan) {
    tone(output, glass, note, at, level, .94, { pan });
    tone(output, null, note + 19.1, at, level * .23, .23, { pan, attack: .002 });
    tone(output, felt, note, at + .28, level * .16, .82, { pan: -pan, attack: .017 });
  }

  // Root, close voicing, then a syncopated answer above the chord.
  const bars = [
    [38, [54, 57, 61, 64], [78, 81, 76, 73]],
    [42, [52, 57, 61, 66], [73, 76, 69, 76]],
    [43, [54, 57, 59, 62], [71, 74, 78, 81]],
    [45, [52, 57, 62, 66], [76, 74, 69, 73]],
    [35, [54, 57, 62, 66], [78, 81, 86, 83]],
    [37, [52, 57, 61, 64], [81, 76, 73, 76]],
    [43, [54, 57, 59, 62], [74, 71, 69, 66]],
    [45, [52, 55, 59, 61], [69, 71, 73, 76]],
  ];
  let band, start, step, tick, timer, concert;

  function playStep(i, at) {
    const bar = Math.floor(i / 16);
    const pos = i % 16;
    const [low, chord, melody] = bars[bar % bars.length];
    const night = document.documentElement.dataset.mode === 'dark';
    const big = concert && bar >= 2 && bar % 16 !== 14;
    const build = concert && (bar === 1 || bar % 16 === 15);
    const lift = big && bar % 8 >= 4;
    const chorus = big && bar % 16 >= 8 && !build;
    if (!pos) {
      // Slightly detuned pairs spread the pad, leaving the middle for the lead.
      chord.forEach((key, j) => {
        const time = at + j * .016;
        const volume = big ? .041 : .027;
        tone(band, felt, key, time, volume, 3.2, { pan: -.56, attack: .075, hold: big ? .37 : 1.1 });
        tone(band, null, key + .065, time, volume, 3.5, { pan: .56, attack: .18, hold: big ? .51 : 1.24 });
      });
      if (build) brush(band, at + .35, 2700, .081, 1.7, .1, 1.5);
      if (big && bar % 4 === 2) brush(band, at, 6000, .112, 1.52, -.3);
    }
    const phrase = (bar >> 3) % 2 ? [0, 5, 8, 14] : [0, 3, 7, 10];
    const note = phrase.indexOf(pos);
    if (note >= 0 && (concert || (bar % 2 === 0 && note !== 1) || note === 2)) {
      const key = melody[note];
      if (concert) {
        tone(band, reed, key - 12, at, .09, .67, { pan: .12, attack: .012, bend: note ? -.4 : -2, hold: chorus ? .22 : .055 });
        chime(band, key, at, .065, -.24);
        if (chorus) tone(band, felt, key + .08, at, .043, .73, { pan: .37, attack: .025, bend: -1, hold: .18 });
      } else if (bar % 4 !== 3) {
        chime(band, key - (night ? 12 : 0), at, .033, .32 * Math.cos(i));
      }
    }
    if (!concert) {
      if (pos === 0 || pos === 10) tone(band, bass, low, at, pos ? .042 : .088, 1.84, { attack: .045, hold: .26 });
      if (pos === 6 || pos === 14) tone(band, felt, chord[bar % 4] + 12, at, .026, .7, { pan: -.38 });
      if (!night && bar % 4 === 3 && pos >= 12) tone(band, glass, chord[pos - 12] + 24, at, .023, .83, { pan: .4 });
      if (night && pos === 8) tone(band, reed, chord[2] - 12, at, .027, 1.8, { pan: .35, attack: .42, bend: -.18 });
      if (bar % 8 >= 4 && pos % 4 === 2) brush(band, at, 6400, .018, .12, .3);
      return;
    }

    // Sixteenths climb into the downbeat. A brief break at bar 14
    // lets the lead come through before the next pass.
    if (pos % 2 === 0 || lift || build) {
      const key = chord[[0, 2, 1, 3, 2, 1, 3, 1][(pos >> 1)]] + (pos % 2 ? 24 : 12);
      tone(band, glass, key, at, pos % 2 ? .026 : .052, .34, { pan: pos % 4 < 2 ? -.6 : .6 });
    }
    if (build && (pos % 2 === 0 || pos > 11)) brush(band, at, 1750 + 170 * pos, .026 + .007 * pos, .14, -.16);
    if (!big) {
      if (pos === 0) tone(band, bass, low, at, .15, 2.38, { attack: .01, hold: 1 });
      return;
    }
    if (pos % 4 === 0) {
      tone(band, null, 32, at, .36, .48, { attack: .003, bend: 27, hold: .039 });
      brush(band, at, 3100, .068, .049, 0);
    }
    if (pos === 4 || pos === 12) {
      tone(band, felt, 55, at, .102, .21, { attack: .003, bend: 5 });
      brush(band, at, 1850, .21, .29, -.15);
      brush(band, at + .019, 4600, .125, .17, .23);
    }
    if (pos % 4 === 2 || (lift && pos % 2)) brush(band, at, 7800, pos % 2 ? .038 : .085, pos % 2 ? .065 : .165, .4);
    if ((chorus ? [2, 5, 7, 10, 13, 14] : [1, 3, 6, 9, 11, 14]).includes(pos)) {
      const key = low + (pos % 4 === 3 ? 12 : 0);
      tone(band, bass, key, at, .19, .46, { attack: .009, bend: .3, hold: .072 });
      tone(band, reed, key + 12, at, .055, .28, { pan: -.09, bend: chorus ? 12 : 0 });
    }
  }

  // Schedule against the audio clock so canvas frame times can't move the beat.
  function schedule() {
    const now = context.currentTime;
    tick = Math.max(tick, Math.ceil((now - start - .02) / step));
    while (start + tick * step < now + .17) {
      playStep(tick, start + tick * step);
      tick++;
    }
  }

  function stop() {
    clearInterval(timer);
    if (!band) return;
    const last = band;
    last.gain.setTargetAtTime(0, context.currentTime, .055);
    setTimeout(() => last.disconnect(), 450);
    band = null;
  }

  function play(fast) {
    stop();
    concert = fast;
    band = bus();
    step = 15 / (concert ? 124 : 90);
    start = context.currentTime + .015;
    tick = 0;
    schedule();
    timer = setInterval(schedule, 65);
  }

  // When scrubbing through the palettes, lead with a single note instead
  // of piling entire arpeggios on top of one another.
  let lastPhrase = -1;
  function phrase(notes, gain = .1, spacing = .084, pan = 0) {
    const now = context.currentTime;
    if (now - lastPhrase < .15 && notes.length > 1) notes = notes.slice(0, 1);
    lastPhrase = now;
    notes.forEach((note, i) => chime(effects, note, now + i * spacing, gain * (1 - .085 * i), pan));
  }

  function pop(note, amount = 1, pan = 0) {
    const now = context.currentTime;
    tone(effects, felt, note, now, .115 * amount, .16, { pan, attack: .003, bend: 12 });
    brush(effects, now, 3200, .041 * amount, .042, pan);
  }

  function rustle() {
    brush(effects, context.currentTime, 2300, .077, .19, -.25, .036);
    brush(effects, context.currentTime + .056, 4300, .041, .24, .25, .052);
  }

  return {
    play, stop, phrase, pop, rustle,
    beats: () => (context.currentTime - start) / (4 * step),
    fade: audible => mix.gain.setTargetAtTime(audible ? 1 : 0, context.currentTime, .021),
  };
}
