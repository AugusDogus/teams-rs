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
