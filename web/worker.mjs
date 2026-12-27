// SPDX-License-Identifier: LGPL-2.0-or-later
import { openWav } from './encoder.mjs';

let recording;
self.onmessage = async ({ data }) => {
  try {
    if (data.file) {
      const response = await fetch('./granule.wasm');
      if (!response.ok) throw new Error('Cannot load the Granule encoder');
      const module = await WebAssembly.compile(await response.arrayBuffer());
      recording = await openWav(module, data.file);
      const { info, duration } = recording;
      self.postMessage({ type: 'ready', info, duration, levels: await peaks(data.file, info) });
      return;
    }
    const start = performance.now();
    let last = start;
    const mp3 = await recording.encode({
      kbps: data.kbps,
      gapless: data.gapless,
      metadata: data.metadata,
      onProgress(fraction) {
        if (performance.now() - last < 80) return;
        last = performance.now();
        self.postMessage({ type: 'progress', fraction });
      },
    });
    self.postMessage({ type: 'done', mp3, elapsed: performance.now() - start });
  } catch (error) {
    const message = error.message.replace(' (use --raw for PCM)', '')
      .replace(' (use --raw for unbounded PCM pipes)', '');
    self.postMessage({ type: 'error', message });
  }
};

// Sample throughout the file without decoding the entire WAV into memory.
async function peaks(file, { bytes, stride, offset, format }) {
  const count = bytes / stride;
  const levels = new Float32Array(180);
  const window = Math.min(1024, Math.ceil(count / levels.length));
  for (let i = 0; i < levels.length; i++) {
    const start = offset + stride * Math.floor((count - window) * i / (levels.length - 1));
    const data = new DataView(await file.slice(start, start + window * stride).arrayBuffer());
    let peak = 0;
    for (let j = 0; j < window; j++) {
      const p = j * stride;
      const sample = format === 'f32' ? data.getFloat32(p, true)
        : data.getInt16(p + ({ s16: 0, s24: 1, s24in32: 2 })[format], true) / 32768;
      if (Number.isFinite(sample)) peak = Math.max(peak, Math.abs(sample));
    }
    levels[i] = Math.min(1, peak);
  }
  return levels;
}
