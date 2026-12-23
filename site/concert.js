function createConcert(circuit) {
  const canvas = circuit.querySelector('canvas');
  const ctx = canvas.getContext('2d');
  const icons = [];
  const stars = Array.from({ length: 260 }, () => ({
    angle: Math.random() * 2 * Math.PI,
    offset: Math.random(),
    speed: .06 + Math.random() * .13,
    size: .45 + 1.6 * Math.random(),
  }));
  let frame;

  function draw(beat) {
    const side = Math.min(1400, Math.round(canvas.clientWidth * Math.min(2, devicePixelRatio)));
    if (!side || !ctx) return;
    if (canvas.width !== side) canvas.width = canvas.height = side;
    // Use the same coordinates for both screen sizes. Draw the trails
    // behind the chip and keep the chart and its scale completely still.
    const scale = side / 1000;
    ctx.setTransform(scale, 0, 0, scale, side / 2, side / 2);
    ctx.clearRect(-500, -500, 1000, 1000);
    const dark = root.dataset.mode === 'dark';
    const charge = Math.min(1, beat / 8);
    const drop = beat >= 8 && Math.floor(beat / 4) % 16 !== 14;
    const pulse = Math.exp(-5 * (beat % 1)) * (drop ? 1 : .26);
    const hue = 213 + 41 * Math.sin(beat * .27) + 110 * Math.min(1, Math.max(0, (beat % 64 - 30) / 3));
    const orbit = 235 + 42 * charge + 16 * pulse;
    const angle = beat * .17;
    const tau = Math.PI * 2;
    ctx.globalCompositeOperation = dark ? 'lighter' : 'source-over';
    const glow = ctx.createRadialGradient(0, 0, 60, 0, 0, 485);
    glow.addColorStop(0, `hsl(${hue} 94% 64% / .82)`);
    glow.addColorStop(.52, `hsl(${hue + 53} 93% 62% / ${.21 + .13 * pulse})`);
    glow.addColorStop(1, 'transparent');
    ctx.fillStyle = glow;
    ctx.fillRect(-500, -500, 1000, 1000);

    for (const star of stars) {
      const t = (beat * star.speed + star.offset) % 1;
      const a = star.angle + angle * star.speed;
      const x = Math.cos(a), y = Math.sin(a);
      const r = 145 + 343 * t;
      const trail = star.size * (1 + (drop ? 16 : 4) * t ** 2);
      ctx.globalAlpha = Math.sin(t * Math.PI) * (.45 + .52 * charge);
      ctx.strokeStyle = `hsl(${hue + star.offset * 148} 98% ${dark ? 81 : 51}%)`;
      ctx.lineWidth = star.size;
      ctx.beginPath();
      ctx.moveTo(r * x, r * y);
      ctx.lineTo((r + trail) * x, (r + trail) * y);
      ctx.stroke();
    }

    // A bundle of fine, twisting ribbons, with brighter crests on the beat.
    const ink = ctx.createConicGradient(angle * .64, 0, 0);
    [0, 48, 122, 67, -32, 0].forEach((offset, i) => {
      ink.addColorStop(i / 5, `hsl(${hue + offset} 94% ${dark ? 65 : 52}%)`);
    });
    ctx.strokeStyle = ink;
    for (let line = 0; line < 36; line++) {
      const u = line / 35;
      const phase = u * 2.4 + beat * .6;
      ctx.globalAlpha = line % 9 === 0 ? .7 : .15;
      ctx.lineWidth = line % 9 === 0 ? 2.1 : 1.2;
      ctx.beginPath();
      for (let n = 0; n <= 180; n++) {
        const a = n * tau / 180;
        const swell = Math.sin(3 * a + phase) * 31 + Math.sin(5 * a - phase * 1.7) * 18;
        const ripple = drop ? Math.sin(a * 16 + phase) * (4 + pulse * 10) : 0;
        const r = orbit + swell + ripple + (u - .5) * 55;
        ctx.lineTo(r * Math.cos(a), r * Math.sin(a));
      }
      ctx.stroke();
    }

    // Orbiting four-point stars trace the different voices of the arpeggio.
    for (let i = 0; i < 8; i++) {
      const a = (i % 2 ? -1 : 1) * (angle + i * tau / 8);
      const r = orbit + Math.sin(i + angle) * 42 + 35;
      const size = 6 + 18 * Math.max(0, Math.cos((beat * .5 - i * .25) * Math.PI)) ** 6;
      ctx.save();
      ctx.translate(r * Math.cos(a), r * Math.sin(a));
      ctx.rotate(a * .32);
      ctx.globalAlpha = .94;
      ctx.fillStyle = dark ? '#fffbea' : `hsl(${hue + 14 * i} 93% 58%)`;
      ctx.beginPath();
      ctx.moveTo(size, 0);
      for (let j = 0; j < 4; j++) {
        ctx.quadraticCurveTo(.13 * size, .13 * size, 0, size);
        ctx.rotate(tau / 4);
      }
      ctx.fill();
      ctx.restore();
    }

    // On the second phrase the glass icons appear, one per beat.
    // Their translucent glass needs normal compositing even in night mode.
    ctx.globalCompositeOperation = 'source-over';
    const cycle = beat % 64;
    icons.forEach((icon, i) => {
      const appear = Math.min(1, cycle - 15 - i, 56 - cycle);
      if (appear <= 0 || !icon.naturalWidth) return;
      const a = i * tau / icons.length + angle;
      const r = (1 - (1 - appear) ** 3) * (orbit + 13 * Math.cos(2 * a + beat));
      const size = (74 + 14 * Math.sin(a) + pulse * 15) * appear;
      ctx.save();
      ctx.translate(r * Math.cos(a), r * Math.sin(a));
      ctx.rotate(.4 * Math.sin(beat + i));
      ctx.globalAlpha = appear;
      ctx.drawImage(icon, -size / 2, -size * .42, size, size * .84);
      ctx.restore();
    });
    circuit.style.setProperty('--beat', pulse);
    circuit.style.setProperty('--tilt', Math.sin(angle * 2) * 12 + 'deg');
  }

  function start(clock) {
    circuit.classList.add('playing');
    if (!icons.length) {
      for (const name of ['archive', 'drafts', 'chat', 'pencil', 'activity', 'channels', 'send']) {
        const icon = new Image();
        icon.src = 'glass/' + name + '.webp';
        icons.push(icon);
      }
    }
    let last = -Infinity;
    function animate(now) {
      if (root.hasAttribute('data-paused')) {
        draw(4);
        return;
      }
      if (now - last >= 1000 / 30 - 1) {
        draw(Math.max(0, clock()));
        last = now;
      }
      frame = requestAnimationFrame(animate);
    }
    animate(performance.now());
  }
  function stop() {
    cancelAnimationFrame(frame);
    circuit.classList.remove('playing');
  }
  return { start, stop };
}
