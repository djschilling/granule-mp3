// SPDX-License-Identifier: LGPL-2.0-or-later
import { createEncoder, readMetadata, recordingInfo } from './encoder.mjs';
import { openOutput } from './recording-store.mjs';

let module, encoder, options, port, output, initialMetadata;
let closed = false;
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

async function fail(error) {
  if (closed) return;
  closed = true;
  port?.close();
  encoder?.cancel();
  await output?.abort();
  postMessage({ type: 'error', message: error.message });
}

async function receive(data) {
  if (closed) return;
  if (data === 'end' || data === 'overrun') {
    port.close();
    if (data === 'overrun') postMessage({ type: 'overrun' });
    if (!samples) throw new Error('No audio captured. Check the microphone and try again.');
    await output.write(encoder.finish(), true);
    const { backedUp, direct } = output.status;
    // Without a second copy, an enlarged prefix would overwrite audio.
    // Preserve the full recording even when storage failed after a marker.
    const omitMarkers = direct && !backedUp && options.metadata !== initialMetadata;
    const prefix = recordingInfo(module, omitMarkers ? { ...options, metadata: initialMetadata } : options, samples);
    const result = await output.finish(prefix);
    if (omitMarkers) result.warning = 'Backup lost. The saved MP3 omits live chapter markers.';
    postMessage({ type: 'done', ...result, backedUp, samples, interrupted: data === 'overrun',
      levels: peaks.slice(0, count + Number(blocks > 0)) });
    closed = true;
    return;
  }
  await output.write(encoder.push(data));
  samples += data.length;
  port.postMessage('ack');
  let peak = 0;
  for (const value of data) peak = Math.max(peak, Math.abs(value));
  peak = Math.min(1, peak);
  addPeak(peak);
  postMessage({ type: 'level', samples, peak, ...output.status });
}

self.onmessage = async ({ data }) => {
  try {
    if (data.type === 'init') {
      const response = await fetch('./granule.wasm', { mode: 'same-origin', redirect: 'error' });
      if (!response.ok) throw new Error('Cannot load the Granule encoder.');
      module = await WebAssembly.compile(await response.arrayBuffer());
      options = { gapless: true, ...data.options, channels: 1 };
      // Chapters and gapless trim both depend on the final sample count.
      initialMetadata = await readMetadata(options.metadata);
      options.metadata = initialMetadata;
      encoder = createEncoder(module, { ...options, metadata: undefined, gapless: false });
      // At low bitrates the Info frame can be larger than an audio frame.
      // A fixed list of chapters has the same size for every valid duration.
      let offset = 0;
      if (options.destination && (options.gapless || initialMetadata)) {
        const last = initialMetadata?.chapters?.at(-1)?.startMs ?? 0;
        const minimum = Math.floor(last * options.sampleRate / 1000) + 1;
        offset = recordingInfo(module, options, minimum).length;
      }
      output = await openOutput({ ...options, offset });
      postMessage({ type: 'ready', ...output.status });
    } else if (data.type === 'connect') {
      port = data.port;
      // Keep writes and the final drain ordered. Acknowledge only after
      // storage catches up, so the worklet's queue limit also bounds I/O.
      let pending = Promise.resolve();
      port.onmessage = ({ data }) => {
        pending = pending.then(() => receive(data)).catch(fail);
      };
    } else if (data.type === 'chapter' && samples) {
      const startMs = Math.floor((samples - 1) * 1000 / options.sampleRate);
      const chapters = options.metadata?.chapters ?? [];
      if (chapters.length >= 255 || chapters.at(-1)?.startMs >= startMs) return;
      const count = chapters.length + 1;
      const marker = { startMs, title: 'Chapter ' + count };
      options.metadata = { ...options.metadata, chapters: [...chapters, marker] };
      postMessage({ type: 'chapter', count, startMs });
    } else if (data.type === 'stop') {
      // The worklet replies with its partial block before the end marker.
      port.postMessage('stop');
    }
  } catch (error) {
    fail(error);
  }
};
