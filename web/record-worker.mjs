// SPDX-License-Identifier: LGPL-2.0-or-later
import { createEncoder, recordingInfo } from './encoder.mjs';

let module, encoder, options, port;
const chunks = [];
let samples = 0;

// Keep a bounded overview for the finished recording. Merge adjacent
// peaks when the buffer fills instead of retaining a PCM copy.
const peaks = new Float32Array(360);
let count = 0, group = 1, blocks = 0;
function addPeak(peak) {
  peaks[count] = Math.max(peaks[count], peak);
  if (++blocks < group) return;
  blocks = 0;
  if (++count < peaks.length) return;
  count /= 2;
  for (let i = 0; i < count; i++) peaks[i] = Math.max(peaks[2 * i], peaks[2 * i + 1]);
  peaks.fill(0, count);
  group *= 2;
}

function fail(error) {
  port?.close();
  encoder?.cancel();
  postMessage({ type: 'error', message: error.message });
}

function append(chunk) {
  if (chunk.length) chunks.push(chunk);
}

function receive({ data }) {
  try {
    if (data === 'overrun') throw new Error('Encoding could not keep up. Close other apps and try again.');
    if (data === 'end') {
      port.close();
      if (!samples) throw new Error('No audio captured. Check the microphone and try again.');
      append(encoder.finish());
      if (options.gapless) chunks.unshift(recordingInfo(module, options, samples));
      const mp3 = new Blob(chunks, { type: 'audio/mpeg' });
      postMessage({ type: 'done', mp3, samples, levels: peaks.slice(0, count + Number(blocks > 0)) });
      return;
    }
    append(encoder.push(data));
    samples += data.length;
    port.postMessage('ack');
    let peak = 0;
    for (const value of data) peak = Math.max(peak, Math.abs(value));
    peak = Math.min(1, peak);
    addPeak(peak);
    postMessage({ type: 'level', samples, peak });
  } catch (error) {
    fail(error);
  }
}

self.onmessage = async ({ data }) => {
  try {
    if (data.type === 'init') {
      const response = await fetch('./granule.wasm', { mode: 'same-origin', redirect: 'error' });
      if (!response.ok) throw new Error('Cannot load the Granule encoder.');
      module = await WebAssembly.compile(await response.arrayBuffer());
      options = { ...data.options, channels: 1 };
      encoder = createEncoder(module, { ...options, gapless: false });
      postMessage({ type: 'ready' });
    } else if (data.type === 'connect') {
      port = data.port;
      port.onmessage = receive;
    } else if (data.type === 'stop') {
      // The worklet replies with its partial block before the end marker.
      port.postMessage('stop');
    }
  } catch (error) {
    fail(error);
  }
};
