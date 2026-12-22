// SPDX-License-Identifier: LGPL-2.0-or-later
export const rounds = 10;

// Keep the original fmt chunk, including extensible WAV layouts and any padding.
// Short excerpts fit in RIFF even when the full recording needs RF64.
export async function excerpt(file, { rate, stride, offset, bytes }, position) {
  const count = bytes / stride;
  const start = Math.max(0, Math.min(Math.floor(position * rate), count - rate));
  const frames = Math.min(count - start, rate * 20, Math.floor(16 * 1024 ** 2 / stride));
  if (frames < rate / 4) throw new Error('Choose at least a quarter second of audio.');
  const header = await file.slice(0, offset).arrayBuffer();
  const view = new DataView(header);
  const length = frames * stride;
  if (view.getUint32(0) === 0x52463634) { // RF64
    // Keep the header offsets. The original ds64 values belong to the full file.
    view.setUint32(0, 0x52494646); // RIFF
    view.setUint32(12, 0x4a554e4b); // JUNK
  }
  view.setUint32(4, offset + length + (length % 2) - 8, true);
  view.setUint32(offset - 4, length, true);
  const from = offset + start * stride;
  const clip = new Blob([header, file.slice(from, from + length), new Uint8Array(length % 2)],
    { type: 'audio/wav' });
  return { clip, start: start / rate, duration: frames / rate };
}

// Use independent fair draws. Never balance the sequence or expose interim scores.
export function blindTest(draw = () => crypto.getRandomValues(new Uint8Array(1))[0] & 1) {
  let index = 0;
  let correct = 0;
  let x = draw();
  return {
    get trial() { return Math.min(index + 1, rounds); },
    get x() { return x; },
    answer(choice) {
      if (index >= rounds || (choice !== 0 && choice !== 1)) throw new Error('Invalid answer');
      if (choice === x) correct++;
      if (++index === rounds) return correct;
      x = draw();
      return null;
    },
  };
}

// Some MP3 decoders leave encoder delay or an Info frame in the decoded PCM.
// Correlate a sparse set of samples across the clip, then trim to common bounds.
// Prefer zero delay in a tie (e.g. silence or periodic material).
export function delay(reference, decoded, sampleRate) {
  const limit = Math.min(Math.ceil(sampleRate * 0.08), decoded.length - reference.length + 8);
  const length = Math.min(reference.length, decoded.length - limit);
  const step = Math.max(1, Math.floor(length / 768));
  let best = 0, highest = -1;
  for (let shift = 0; shift <= limit; shift++) {
    let cross = 0, power = 0;
    for (let i = 0; i < length; i += step) {
      const sample = decoded[i + shift];
      cross += reference[i] * sample;
      power += sample * sample;
    }
    const score = power ? cross / Math.sqrt(power) : 0;
    if (score > highest) {
      highest = score;
      best = shift;
    }
  }
  return best;
}

function measure(channels, offset, frames) {
  let energy = 0, peak = 0;
  for (const data of channels) {
    for (let i = offset; i < offset + frames; i++) {
      const v = data[i];
      energy += v * v;
      peak = Math.max(peak, Math.abs(v));
    }
  }
  return { rms: Math.sqrt(energy / (channels.length * frames)), peak };
}

// The browser decodes all versions at the same context rate. Match RMS using
// attenuation only, leaving headroom for decoded peaks and crossfades.
export function prepare(buffers) {
  const { sampleRate, numberOfChannels } = buffers[0];
  const tracks = buffers.map(buffer => {
    if (buffer.sampleRate !== sampleRate || buffer.numberOfChannels !== numberOfChannels) {
      throw new Error('The browser decoded different audio layouts.');
    }
    const channels = Array.from({ length: numberOfChannels }, (_, i) => buffer.getChannelData(i));
    return { buffer, channels, offset: 0 };
  });
  const original = tracks[0];
  let channel = 0;
  if (numberOfChannels === 2) {
    const energy = data => measure([data], 0, data.length).rms;
    if (energy(original.channels[1]) > energy(original.channels[0])) channel = 1;
  }
  for (const track of tracks.slice(1)) {
    const extra = track.buffer.length - original.buffer.length;
    if (extra < -8 || extra > sampleRate * 0.13) throw new Error('The browser could not align the MP3.');
    if (extra > 8) track.offset = delay(original.channels[channel], track.channels[channel], sampleRate);
  }
  const frames = Math.min(...tracks.map(t => t.buffer.length - t.offset));
  const stats = tracks.map(t => measure(t.channels, t.offset, frames));
  const target = Math.min(...stats.map(s => s.rms / Math.max(1, s.peak / 0.95)));
  if (!Number.isFinite(target) || target <= 0) throw new Error('Choose an excerpt with audible sound.');
  return {
    duration: frames / sampleRate,
    tracks: tracks.map((t, i) => ({
      buffer: t.buffer, offset: t.offset / sampleRate, gain: target / stats[i].rms,
    })),
  };
}
