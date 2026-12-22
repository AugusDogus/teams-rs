// The file input is opened synchronously in the Rune press handler.
export function chooseFiles(accept, multiple) {
  return new Promise((resolve, reject) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = accept;
    input.multiple = multiple;
    input.onchange = () => resolve(Array.from(input.files));
    input.oncancel = () => resolve([]);
    input.onerror = reject;
    input.click();
  });
}

// Effects are optional and substantially larger than this camera bridge.
// Keep their runtime and model off the page until a background is selected.
let effects;
function loadEffects() {
  if (window.createTeamsBackground) return Promise.resolve(window.createTeamsBackground);
  return effects ??= new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.src = 'camera-effects.js';
    script.onload = () => resolve(window.createTeamsBackground);
    script.onerror = reject;
    document.head.append(script);
  }).catch(error => {
    effects = null;
    throw error;
  });
}

const width = 480, height = 270;

export class Camera {
  constructor(frame, report) {
    this.frame = frame;
    this.report = report;
  }

  async start() {
    const video = document.createElement('video');
    this.video = video;
    video.muted = true;
    video.playsInline = true;
    const fail = message => {
      if (this.video !== video) return;
      this.stop();
      this.report(message, true);
    };
    if (!navigator.mediaDevices?.getUserMedia) {
      fail('Camera access needs a secure browser window. Open teams.rs over HTTPS and try again.');
      return;
    }
    this.onHide = event => {
      if (event.type === 'pagehide' || document.hidden) {
        fail('Camera stopped while this tab was hidden. Turn it on to resume.');
      }
    };
    document.addEventListener('visibilitychange', this.onHide);
    window.addEventListener('pagehide', this.onHide);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: 'user', width: { ideal: 640 }, height: { ideal: 360 } },
        audio: false,
      });
      // The user may have closed the preview with permission still pending.
      if (this.video !== video) {
        stream.getTracks().forEach(track => track.stop());
        return;
      }
      video.srcObject = stream;
      stream.getVideoTracks()[0].onended = () => fail('Camera disconnected. Check the device and turn it on again.');
      await video.play();
    } catch (error) {
      fail(error.name === 'NotAllowedError'
        ? 'Camera access was blocked. Allow camera access in your browser and try again.'
        : 'The camera could not start. Check the connection and close other apps using it.');
      return;
    }

    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    let last = 0;
    const schedule = () => {
      if (this.video !== video) return;
      this.tick = video.requestVideoFrameCallback?.(draw) ?? requestAnimationFrame(draw);
    };
    const draw = async now => {
      if (this.video !== video) return;
      if (now - last < (this.background ? 75 : 40) || !video.videoWidth) return schedule();
      last = now;
      const background = this.background;
      const scale = Math.max(width / video.videoWidth, height / video.videoHeight);
      const w = scale * video.videoWidth, h = scale * video.videoHeight;
      context.setTransform(-1, 0, 0, 1, (width + w) / 2, (height - h) / 2);
      context.drawImage(video, 0, 0, w, h);
      context.resetTransform();
      if (background) {
        try {
          const process = await background;
          if (background === this.background) await process(context);
        } catch {
          if (background === this.background) {
            this.background = null;
            this.report('Camera effects could not load. The preview will continue without a background.', false);
          }
        }
      }
      if (this.video === video && background === this.background) {
        this.frame(width, height, context.getImageData(0, 0, width, height).data);
      }
      schedule();
    };
    schedule();
  }

  effect(mode, bytes) {
    this.background = null;
    if (!this.video || mode === 'off') return;
    // Blob snapshots the Wasm memory before this synchronous call returns.
    const picture = mode === 'image' ? new Blob([bytes]) : null;
    const pending = loadEffects().then(create => create(picture));
    this.background = pending;
    // A paused or closed preview may never request another frame.
    pending.catch(() => {
      if (this.background === pending) {
        this.background = null;
        this.report('Could not load this background. Try another picture or choose None.', false);
      }
    });
  }

  stop() {
    const video = this.video;
    if (!video) return;
    this.video = this.background = null;
    document.removeEventListener('visibilitychange', this.onHide);
    window.removeEventListener('pagehide', this.onHide);
    this.onHide = null;
    if (this.tick != null) {
      if (video.cancelVideoFrameCallback) video.cancelVideoFrameCallback(this.tick);
      else cancelAnimationFrame(this.tick);
      this.tick = null;
    }
    video.srcObject?.getTracks().forEach(track => track.stop());
    video.srcObject = null;
  }
}

// A separate classic script keeps the video out of the initial download
// and avoids a tainted canvas when browsing an offline file:// checkout.
const recordings = new Map();
function loadRecording(id) {
  if (!recordings.has(id)) {
    const pending = new Promise((resolve, reject) => {
      const script = document.createElement('script');
      script.src = `stories/${id}.js`;
      script.onload = () => {
        const data = id === 'review' ? window.teamsReviewVideo : script.recording;
        if (data) resolve(data);
        else reject(new Error('Missing sample media'));
      };
      script.onerror = reject;
      document.head.append(script);
    });
    recordings.set(id, pending.catch(error => {
      recordings.delete(id);
      throw error;
    }));
  }
  return recordings.get(id);
}

export async function downloadRecording(id, title) {
  const link = document.createElement('a');
  link.href = await loadRecording(id);
  link.download = title + '.webm';
  link.click();
}

// Decode only bundled meetings. The Rune player owns the controls and clock.
export class Sample {
  constructor(id, frame, wake) {
    const video = this.video = document.createElement('video');
    video.playsInline = true;
    video.preload = 'auto';
    this.closed = false;
    // A transcript tap can arrive while the clip is still downloading.
    this.pending = { position: 0, playing: false };
    const canvas = document.createElement('canvas');
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    let last = -1;
    const draw = () => {
      if (this.closed || !video.videoWidth || video.readyState < 2 || video.seeking || last === video.currentTime) return;
      last = video.currentTime;
      if (canvas.width !== video.videoWidth) {
        canvas.width = video.videoWidth;
        canvas.height = video.videoHeight;
      }
      ctx.drawImage(video, 0, 0);
      frame(canvas.width, canvas.height, ctx.getImageData(0, 0, canvas.width, canvas.height).data);
    };
    // Copy only decoded frames, even on high refresh rate displays.
    const schedule = video.requestVideoFrameCallback?.bind(video) ?? requestAnimationFrame;
    const cancel = video.cancelVideoFrameCallback?.bind(video) ?? cancelAnimationFrame;
    const tick = () => {
      draw();
      if (!this.closed && !video.paused) this.frame = schedule(tick);
    };
    this.cancel = () => { if (this.frame !== undefined) cancel(this.frame); };
    video.onplaying = () => {
      this.cancel();
      if (video.videoWidth) tick();
    };
    video.onloadeddata = video.onseeked = () => { draw(); wake(); };
    video.onpause = video.onended = video.ondurationchange = wake;
    this.fail = () => {
      this.failed = true;
      wake();
    };
    video.onerror = this.fail;
    this.hide = () => { if (document.hidden) this.pause(); };
    document.addEventListener('visibilitychange', this.hide);
    this.offscreen = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) this.pause();
    });
    this.offscreen.observe(document.getElementById('demo'));
    loadRecording(id).then(url => {
      if (this.closed) return;
      const { position, playing } = this.pending;
      this.pending = null;
      video.src = url;
      if (position) video.currentTime = position;
      if (playing) this.play();
    }, () => {
      if (!this.closed) this.fail();
    });
  }

  play() {
    if (this.pending) {
      this.pending.playing = true;
      return;
    }
    this.video.play().catch(error => {
      if (!this.closed && error.name !== 'AbortError') this.fail();
    });
  }
  pause() {
    if (this.pending) this.pending.playing = false;
    else this.video.pause();
  }
  seek(seconds) {
    if (this.pending) this.pending.position = seconds;
    else this.video.currentTime = seconds;
  }
  rate(value) { this.video.defaultPlaybackRate = this.video.playbackRate = value; }
  mute(value) { this.video.muted = value; }
  volume(value) { this.video.volume = value; }
  position() { return this.pending?.position ?? this.video.currentTime; }
  duration() { return this.video.duration || 0; }
  playing() { return this.pending?.playing ?? (!this.video.paused && !this.video.ended); }
  ended() { return this.video.ended; }
  muted() { return this.video.muted; }
  error() { return Boolean(this.failed); }
  close() {
    document.removeEventListener('visibilitychange', this.hide);
    this.offscreen.disconnect();
    this.cancel();
    const video = this.video;
    video.onloadeddata = video.onseeked = video.onpause = video.onended = null;
    video.onplaying = video.ondurationchange = video.onerror = null;
    video.pause();
    video.removeAttribute('src');
    video.load();
    this.closed = true;
  }
}

export function downloadSample(name, bytes) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
}

// Use one private canvas for the visible emoji rows. The browser supplies
// its own color emoji font, so opening the picker never downloads artwork.
let emojiContext;
export function emojiPixels(glyph, size) {
  if (!emojiContext) {
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = size;
    emojiContext = canvas.getContext('2d', { willReadFrequently: true });
    if (!emojiContext) return new Uint8Array();
    emojiContext.font = `${size * .78}px "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", emoji`;
    emojiContext.textAlign = 'center';
    emojiContext.textBaseline = 'middle';
  }
  emojiContext.clearRect(0, 0, size, size);
  emojiContext.fillText(glyph, size / 2, size / 2, size);
  return emojiContext.getImageData(0, 0, size, size).data;
}
