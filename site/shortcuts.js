const shortcuts = [
  { id: 'lens', keys: 'Mod K', title: 'Find that conversation.', text: 'Search chats, people and messages.', angle: 11, glow: '#56cbff66' },
  { id: 'archive', keys: 'Mod S', title: 'Stash a message.', text: 'Pick it up later in any chat.', angle: -12, glow: '#9864ff66' },
  { id: 'date', keys: 'Mod 4', title: 'Open your calendar.', text: 'Join a meeting right from the event.', angle: -16, glow: '#f4603366' },
  { id: 'camera', keys: 'Mod Shift O', title: 'Toggle your camera.', text: 'Go on or off video during a call.', angle: 15, glow: '#66fb9366' },
  { id: 'mic', keys: 'Mod Shift M', title: 'Mute your mic.', text: 'Press again to unmute.', angle: 7, glow: '#fd589966' },
  { id: 'activity', keys: 'Mod 1', title: 'Open Activity.', text: 'See mentions, replies and reactions.', angle: 24, glow: '#ffbc4166' },
  { id: 'chat', keys: 'Mod 2', title: 'Back to chat.', text: 'Return to your last conversation.', angle: -7, glow: '#4864ff66' },
  { id: 'pencil', keys: 'Mod N', title: 'Start a chat.', text: 'Pick someone to write to.', angle: -9, glow: '#a572ff66' },
  { id: 'send', keys: 'Enter', title: 'Send a message.', text: 'Use Shift and Enter for a new line.', angle: 19, glow: '#64cbfc66' },
];

const desk = document.querySelector('.keys');
const legend = document.querySelector('.legend');
const compact = matchMedia('(max-width: 700px)');
const modifier = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : 'Ctrl';
let selected = 0;
let width, height, size;
let drag;
let frameId;

function select(index) {
  selected = index;
  desk.dispatchEvent(new CustomEvent('shortcut', { detail: index }));
  const { keys, title, text, glow } = shortcuts[index];
  const caps = keys.replace('Mod', modifier).split(' ').map(word => {
    const cap = document.createElement('kbd');
    cap.textContent = word;
    return cap;
  });
  document.querySelector('#chord').replaceChildren(...caps);
  document.querySelector('#action').textContent = title;
  document.querySelector('#detail').textContent = text;
  desk.parentElement.style.setProperty('--glow', glow);
  pieces.forEach(({ button }, i) => {
    button.ariaPressed = String(index === i);
    button.tabIndex = index === i ? 0 : -1;
    // In the phone carousel the nearest neighbours peek in from either edge.
    const count = shortcuts.length;
    const middle = Math.floor(count / 2);
    const offset = (i - index + count + middle) % count - middle;
    button.style.setProperty('--offset', offset);
    // The farthest piece wraps to the other side without crossing the screen.
    button.classList.toggle('outside', Math.abs(offset) > 2);
  });
}

const pieces = shortcuts.map(({ id, title, glow }, index) => {
  const button = document.createElement('button');
  button.className = 'key';
  button.ariaLabel = title;
  button.style.setProperty('--glow', glow);
  button.style.setProperty('--phase', `${-index * 1.71}s`);
  const img = new Image();
  img.loading = 'lazy';
  img.src = `glass/${id}.webp`;
  img.alt = '';
  button.append(img);
  desk.append(button);
  const piece = { button, x: 0, y: 0, vx: 0, vy: 0, angle: 0 };
  button.addEventListener('click', () => select(index));
  button.addEventListener('keydown', event => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    advance(event.key === 'ArrowLeft' ? -1 : 1);
    pieces[selected].button.focus({ preventScroll: true });
  });
  button.addEventListener('pointerdown', event => {
    if (compact.matches || drag || !event.isPrimary || event.button !== 0) return;
    button.setPointerCapture(event.pointerId);
    drag = { piece, id: event.pointerId, x: event.clientX, y: event.clientY, time: event.timeStamp };
    piece.vx = piece.vy = 0;
  });
  button.addEventListener('pointermove', event => {
    if (drag?.id !== event.pointerId) return;
    const dx = event.clientX - drag.x;
    const dy = event.clientY - drag.y;
    if (!button.classList.contains('dragging') && Math.hypot(dx, dy) < 4) return;
    button.classList.add('dragging');
    const dt = Math.max(8, event.timeStamp - drag.time);
    piece.vx = .35 * piece.vx + .65 * dx / dt;
    piece.vy = .35 * piece.vy + .65 * dy / dt;
    piece.x += dx;
    piece.y += dy;
    Object.assign(drag, { x: event.clientX, y: event.clientY, time: event.timeStamp });
    wake();
  });
  button.addEventListener('lostpointercapture', event => {
    if (drag?.id !== event.pointerId) return;
    const moved = button.classList.contains('dragging');
    button.classList.remove('dragging');
    if (event.timeStamp - drag.time > 80 || reducedMotion.matches) piece.vx = piece.vy = 0;
    drag = null;
    if (moved) wake();
  });
  return piece;
});

function draw(piece) {
  const { x, y, angle, button } = piece;
  button.style.transform = `translate(${x - size / 2}px, ${y - size * .42}px) rotate(${angle}deg)`;
}

function arrange() {
  cancelAnimationFrame(frameId);
  frameId = null;
  if (drag) {
    drag.piece.button.classList.remove('dragging');
    drag = null;
  }
  width = desk.clientWidth;
  height = desk.clientHeight;
  size = Math.min(width * .18, height * .29);
  pieces.forEach((piece, i) => {
    if (compact.matches) {
      piece.button.style.width = piece.button.style.transform = '';
      return;
    }
    const angle = i * 2 * Math.PI / pieces.length;
    piece.x = width * (.5 + .406 * Math.sin(angle));
    piece.y = height * (.5 - .375 * Math.cos(angle));
    piece.angle = shortcuts[i].angle;
    piece.vx = piece.vy = 0;
    piece.button.style.width = `${size}px`;
    draw(piece);
  });
}

// Rounded bodies collide along the line between their centers. The one
// under the pointer has infinite mass until release.
function collide(a, b) {
  const dx = b.x - a.x, dy = b.y - a.y;
  const distance = Math.hypot(dx, dy) || .01;
  const overlap = size * .848 - distance;
  if (overlap <= 0) return;
  const nx = dx || dy ? dx / distance : 1, ny = dy / distance;
  const shareA = drag?.piece === a ? 0 : drag?.piece === b ? 1 : .5;
  const shareB = 1 - shareA;
  const impulse = 1.68 * Math.max(0, (a.vx - b.vx) * nx + (a.vy - b.vy) * ny);
  if (impulse > .22) {
    desk.dispatchEvent(new CustomEvent('impact', { detail: { impulse, x: a.x / width } }));
  }
  a.x -= nx * overlap * shareA;
  a.y -= ny * overlap * shareA;
  b.x += nx * overlap * shareB;
  b.y += ny * overlap * shareB;
  a.vx -= nx * impulse * shareA;
  a.vy -= ny * impulse * shareA;
  b.vx += nx * impulse * shareB;
  b.vy += ny * impulse * shareB;
}

// Bounce off the nearest edge of the central label and the outer bounds.
function contain(b) {
  const x = size * .43, y = size * .36;
  const dx = b.x - width / 2, dy = b.y - height / 2;
  const xLimit = legend.offsetWidth / 2 + x;
  const yLimit = legend.offsetHeight / 2 + y;
  if (Math.abs(dx) < xLimit && Math.abs(dy) < yLimit) {
    if (xLimit - Math.abs(dx) < yLimit - Math.abs(dy)) {
      b.x = width / 2 + Math.sign(dx || 1) * xLimit;
      b.vx *= -.64;
    } else {
      b.y = height / 2 + Math.sign(dy || 1) * yLimit;
      b.vy *= -.64;
    }
  }
  if (b.x < x || b.x > width - x) {
    b.x = Math.max(x, Math.min(b.x, width - x));
    b.vx *= -.64;
  }
  if (b.y < y || b.y > height - y) {
    b.y = Math.max(y, Math.min(b.y, height - y));
    b.vy *= -.64;
  }
}

function wake() {
  if (frameId) return;
  let last = performance.now();
  function step(now) {
    const dt = Math.max(0, Math.min(32, now - last));
    last = now;
    const damping = reducedMotion.matches ? 0 : Math.exp(-dt / 260);
    for (const b of pieces) {
      if (b === drag?.piece) continue;
      b.vx *= damping;
      b.vy *= damping;
      b.x += b.vx * dt;
      b.y += b.vy * dt;
      b.angle += b.vx * dt * .06;
    }
    for (let pass = 0; pass < 3; pass++) {
      pieces.forEach((b, i) => {
        for (let j = 0; j < i; j++) collide(b, pieces[j]);
        contain(b);
      });
    }
    pieces.forEach(draw);
    const moving = pieces.some(b => b !== drag?.piece && Math.hypot(b.vx, b.vy) > .01);
    frameId = moving ? requestAnimationFrame(step) : null;
  }
  frameId = requestAnimationFrame(step);
}

function onSwipe(element, move) {
  let start;
  let swiped = false;
  element.addEventListener('pointerdown', event => {
    swiped = false;
    if (!event.isPrimary || event.pointerType === 'mouse') return;
    start = { id: event.pointerId, x: event.clientX, y: event.clientY };
  });
  element.addEventListener('pointermove', event => {
    if (start?.id !== event.pointerId || reducedMotion.matches) return;
    const dx = event.clientX - start.x;
    if (Math.abs(dx) < 6 && !element.classList.contains('panning')) return;
    element.classList.add('panning');
    element.style.setProperty('--pull', `${dx}px`);
  });
  function release() {
    start = null;
    element.classList.remove('panning');
    element.style.removeProperty('--pull');
  }
  element.addEventListener('pointerup', event => {
    if (start?.id !== event.pointerId) return;
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    release();
    if (Math.abs(dx) < Math.max(36, Math.abs(dy) * 1.25)) return;
    swiped = true;
    move(dx < 0 ? 1 : -1);
  });
  element.addEventListener('pointercancel', release);
  element.addEventListener('click', event => {
    if (!swiped || !event.detail) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }, { capture: true });
}

function advance(step) {
  select((selected + step + pieces.length) % pieces.length);
}
document.querySelector('#previous').onclick = () => advance(-1);
document.querySelector('#next').onclick = () => advance(1);
document.querySelector('#reset').onclick = arrange;
onSwipe(desk, step => {
  if (compact.matches) advance(step);
});
new ResizeObserver(arrange).observe(desk);
select(0);
