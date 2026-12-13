// The same MediaPipe model and planar RGB input as crates/matting/src/prompt.rs.
// No server, worker, or device access. The camera passes us a local canvas.
import { env, InferenceSession, Tensor } from 'onnxruntime-web/wasm';

async function decompress(encoded) {
  const bytes = Uint8Array.fromBase64
    ? Uint8Array.fromBase64(encoded)
    : Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

let session;
async function load() {
  env.wasm.numThreads = 1;
  env.wasm.proxy = false;
  env.wasm.wasmBinary = await decompress(ORT_WASM);
  return InferenceSession.create(await decompress(SELFIE_MODEL), { executionProviders: ['wasm'] });
}

function surface(width, height) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  return canvas.getContext('2d', { willReadFrequently: true });
}

window.createTeamsBackground = async picture => {
  const model = await (session ??= load().catch(error => {
    session = null;
    throw error;
  }));
  const image = picture && await createImageBitmap(picture);
  const small = surface(256, 256);
  const blurred = surface(32, 18);
  const n = 256 * 256;
  const input = new Float32Array(3 * n);
  const tensor = new Tensor('float32', input, [1, 3, 256, 256]);
  return async ctx => {
    const { width, height } = ctx.canvas;
    small.drawImage(ctx.canvas, 0, 0, 256, 256);
    const mask = small.getImageData(0, 0, 256, 256);
    for (let i = 0; i < n; i++) {
      input[i] = mask.data[4 * i] / 255;
      input[n + i] = mask.data[4 * i + 1] / 255;
      input[2 * n + i] = mask.data[4 * i + 2] / 255;
    }
    const { alphas } = await model.run({ pixel_values: tensor });
    const alpha = alphas.data;
    for (let i = 0; i < n; i++) mask.data[4 * i + 3] = 255 * alpha[i];
    alphas.dispose();
    small.putImageData(mask, 0, 0);
    if (!image) blurred.drawImage(ctx.canvas, 0, 0, 32, 18);
    const background = image || blurred.canvas;
    const scale = Math.max(width / background.width, height / background.height);
    const w = background.width * scale, h = background.height * scale;
    ctx.save();
    ctx.globalCompositeOperation = 'destination-in';
    ctx.drawImage(small.canvas, 0, 0, width, height);
    ctx.globalCompositeOperation = 'destination-over';
    ctx.drawImage(background, (width - w) / 2, (height - h) / 2, w, h);
    ctx.restore();
  };
};
