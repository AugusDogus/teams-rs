// The signal only draws while visible. The sky and shortcut icons use CSS.
(() => {
  const motion = document.querySelector('#motion');
  const keys = document.querySelector('.keys');
  const mesh = document.querySelector('#mesh');
  const signal = mesh.parentElement;
  const light = {
    artwork: signal.querySelector('.day'),
    wave: ['#1255c9', '#5433c9', '#a21bbe', '#cf235a'],
    glow: 'multiply',
    blend: 'source-over',
  };
  const dark = {
    artwork: signal.querySelector('.night'),
    wave: ['#74e9ff', '#9c83ff', '#ff79e2', '#ffce83'],
    glow: 'lighter',
    blend: 'lighter',
  };
  const pointer = track(signal);
  let visible = false;
  const { sin, cos, PI } = Math;
  let paused = reducedMotion.matches;
  let last, request, time = 0;

  function track(element) {
    const point = { x: .5, y: .5, force: 0, tx: .5, ty: .5, target: 0 };
    function aim(event) {
      if (paused || !event.isPrimary) return;
      const rect = element.getBoundingClientRect();
      point.tx = (event.clientX - rect.left) / rect.width;
      point.ty = (event.clientY - rect.top) / rect.height;
      point.target = 1;
    }
    function release() { point.target = 0; }
    element.addEventListener('pointerdown', aim);
    element.addEventListener('pointermove', aim);
    element.addEventListener('pointerleave', release);
    element.addEventListener('pointercancel', release);
    element.addEventListener('pointerup', e => { if (e.pointerType !== 'mouse') release(); });
    return point;
  }

  function approach(point, speed) {
    point.x += (point.tx - point.x) * speed;
    point.y += (point.ty - point.y) * speed;
    point.force += (point.target - point.force) * .16;
  }

  // Refract the original LED grid under the pointer. Resample rings
  // of the artwork so hovering over either glyph moves its dots too.
  function refract(ctx, width, height, x, y, seconds, palette) {
    const { artwork } = palette;
    if (pointer.force < .01 || !artwork.naturalWidth) return;
    const radius = height * .39;
    const scale = artwork.naturalWidth / width;
    ctx.save();
    for (let layer = 24; layer > 0; layer--) {
      const t = layer / 24;
      const r = radius * t;
      const zoom = 1 + pointer.force * (1 - t * t) ** 2 * (.45 + .09 * sin(12 * t - 5 * seconds));
      ctx.save();
      ctx.beginPath();
      ctx.arc(x, y, r, 0, 2 * PI);
      ctx.clip();
      ctx.drawImage(artwork, (x - r / zoom) * scale, (y - r / zoom) * scale, 2 * r / zoom * scale,
        2 * r / zoom * scale, x - r, y - r, 2 * r, 2 * r);
      ctx.restore();
    }
    const glow = ctx.createRadialGradient(x, y, 0, x, y, radius);
    glow.addColorStop(0, x < width / 2 ? '#69efff77' : '#ff8ded77');
    glow.addColorStop(.4, '#9278ff60');
    glow.addColorStop(1, '#998aff00');
    ctx.globalCompositeOperation = palette.glow;
    ctx.globalAlpha = pointer.force;
    ctx.fillStyle = glow;
    ctx.fillRect(x - radius, y - radius, radius * 2, radius * 2);
    ctx.restore();
  }

  // Two counter-rotating strands, pinned to the LED edges of the artwork.
  function drawMesh(ctx, width, height, seconds) {
    const palette = root.dataset.mode === 'light' ? light : dark;
    approach(pointer, .32);
    const px = width * pointer.x, py = height * pointer.y;
    refract(ctx, width, height, px, py, seconds, palette);
    const left = width * .293, length = width * .417;
    const gradient = ctx.createLinearGradient(left, 0, left + length, 0);
    gradient.addColorStop(0, palette.wave[0]);
    gradient.addColorStop(.36 + .16 * sin(seconds), palette.wave[1]);
    gradient.addColorStop(.78 + .14 * cos(seconds), palette.wave[2]);
    gradient.addColorStop(1, palette.wave[3]);
    ctx.strokeStyle = ctx.fillStyle = gradient;
    ctx.globalCompositeOperation = palette.blend;
    for (const direction of [-1, 1]) {
      for (let row = 0; row < 14; row++) {
        const t = row / 13;
        const phase = direction * (seconds * 2.1 + t * 2.35);
        const path = new Path2D();
        const lights = new Path2D();
        for (let col = 0; col <= 60; col++) {
          const u = col / 60 + .015 * sin(t * PI + seconds * .7) * sin(col / 60 * PI);
          const x = left + length * u;
          const base = height * (.47 + .095 * (t - .5) + sin(u * PI) * (
            .17 * sin(8 * u - phase) + .09 * cos(11 * u + phase * .7) + .1 * (t - .5)));
          const distance = ((px - x) ** 2 + (py - base) ** 2) / (height * height);
          const pull = pointer.force * Math.exp(-distance * 9);
          const y = base + (py - base) * pull * .85 * sin(PI * u);
          path.lineTo(x, y);
          // A brighter pulse travels along each strand in opposite directions.
          const pulse = Math.max(0, cos(8 * u - 3.6 * seconds * direction + t * .8)) ** 8;
          const r = height * (.0045 + .0025 * cos(u * 9 - phase * 2) + .004 * pulse + .007 * pull);
          lights.moveTo(x + r, y);
          lights.arc(x, y, r, 0, PI * 2);
        }
        ctx.globalAlpha = .055;
        ctx.lineWidth = height * .046;
        ctx.stroke(path);
        ctx.globalAlpha = .28;
        ctx.lineWidth = height * .002;
        ctx.stroke(path);
        ctx.globalAlpha = .85;
        ctx.fill(lights);
      }
    }
  }

  function paint() {
    const width = mesh.clientWidth, height = mesh.clientHeight;
    if (!width || !height) return;
    const scale = Math.min(devicePixelRatio, 2);
    const ctx = mesh.getContext('2d');
    if (!ctx) return;
    if (mesh.width !== Math.round(width * scale) || mesh.height !== Math.round(height * scale)) {
      mesh.width = Math.round(width * scale);
      mesh.height = Math.round(height * scale);
    }
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.save();
    drawMesh(ctx, width, height, time);
    ctx.restore();
  }

  function tick(now) {
    if (now - last >= 1000 / 30 - 1) {
      time += Math.min(now - last, 80) / 1000;
      last = now;
      paint();
    }
    request = requestAnimationFrame(tick);
  }

  function sync() {
    const expanded = root.hasAttribute('data-expanded');
    root.toggleAttribute('data-paused', paused);
    motion.querySelector('span').textContent = paused ? 'Resume animations' : 'Pause animations';
    if (expanded || paused || document.hidden || !visible) {
      cancelAnimationFrame(request);
      request = null;
      return;
    }
    if (request != null) return;
    last = performance.now();
    request = requestAnimationFrame(tick);
  }

  const observer = new IntersectionObserver(entries => {
    for (const { target, isIntersecting } of entries) {
      if (target === mesh) visible = isIntersecting;
      else target.classList.toggle('in-view', isIntersecting);
    }
    sync();
  });
  new ResizeObserver(paint).observe(mesh);
  // Recolour the still frame too when animations are paused.
  new MutationObserver(paint).observe(root, { attributes: true, attributeFilter: ['data-mode'] });
  new MutationObserver(sync).observe(root, { attributes: true, attributeFilter: ['data-expanded'] });
  for (const element of [...document.querySelectorAll('.sky'), mesh, keys]) observer.observe(element);
  motion.addEventListener('click', () => {
    paused = !paused;
    sync();
  });
  reducedMotion.addEventListener('change', () => {
    paused = reducedMotion.matches;
    sync();
  });
  document.addEventListener('visibilitychange', sync);
  sync();
})();
