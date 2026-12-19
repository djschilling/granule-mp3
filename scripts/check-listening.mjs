// SPDX-License-Identifier: LGPL-2.0-or-later
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { blindTest, excerpt, prepare, rounds } from '../target/web/listening.mjs';
import { openWav } from '../target/web/encoder.mjs';
import { player } from '../target/web/player.mjs';
import { sample } from '../target/web/sample.mjs';

const module = new WebAssembly.Module(readFileSync('target/web/granule.wasm'));
const wav = sample();
const { info } = await openWav(module, wav);
const { clip, start, duration } = await excerpt(wav, info, 4);
assert.equal(start, 4);
const sliced = await openWav(module, clip);
assert.equal(sliced.duration, duration);
assert.equal(sliced.info.bytes, info.bytes - 4 * info.rate * info.stride);
assert.deepEqual(await clip.slice(info.offset).arrayBuffer(),
  await wav.slice(info.offset + 4 * info.rate * info.stride).arrayBuffer());
const sizes = [];
for (const kbps of [64, 80, 96, 128]) sizes.push((await sliced.encode({ kbps })).size);
assert(sizes.every((size, i) => size > (sizes[i - 1] ?? 0)));
const long = new Blob([wav, wav.slice(info.offset)]);
const bounded = await excerpt(long, { ...info, bytes: 2 * info.bytes }, 0);
assert.equal((await openWav(module, bounded.clip)).duration, 20);
assert.equal((await excerpt(wav, info, 500)).duration, 1);
await assert.rejects(excerpt(wav, { ...info, bytes: 40 }, 0), /quarter second/);

// Exhaust all ten-round sequences. Scoring must never reveal an interim answer.
assert.equal(rounds, 10);
for (let mask = 0; mask < 2 ** rounds; mask++) {
  let index = 0;
  const test = blindTest(() => (mask >> index++) & 1);
  let score = 0;
  for (let i = 0; i < rounds; i++) {
    assert.equal(test.trial, i + 1);
    assert.equal(test.x, (mask >> i) & 1);
    if (test.x === 0) score++;
    assert.equal(test.answer(0), i === rounds - 1 ? score : null);
  }
  assert.equal(index, rounds);
  assert.throws(() => test.answer(0));
}

// Model a decoder retaining delay and padding. Use the right channel only.
const rate = 48000;
const signal = Float32Array.from({ length: rate }, (_, i) => Math.sin(i * i * 0.0007) * 0.6);
const shifted = new Float32Array(rate + 2304);
shifted.set(signal.map(x => x / 2), 1105);
function buffer(right) {
  const left = new Float32Array(right.length);
  return { length: right.length, numberOfChannels: 2, sampleRate: rate,
    getChannelData: i => i ? right : left };
}
const aligned = prepare([buffer(signal), buffer(shifted), buffer(signal)]);
assert.equal(aligned.duration, 1);
assert.deepEqual(aligned.tracks.map(t => t.offset), [0, 1105 / rate, 0]);
assert.deepEqual(aligned.tracks.map(t => t.gain), [0.5, 1, 0.5]);
assert.throws(() => prepare([buffer(new Float32Array(rate))]), /audible/);
assert.throws(() => prepare([buffer(signal), buffer(signal.subarray(400))]), /align/);
// A, B and X must stay on the same timeline even when X repeats A.
const starts = [], stops = [], gains = [];
const context = {
  currentTime: 0, sampleRate: rate,
  createBufferSource() {
    return {
      start(at, offset) { starts.push({ at, offset, length: this.loopEnd - this.loopStart }); },
      stop(at) { stops.push(at); },
      connect(node) { return node; },
    };
  },
  createGain() {
    const gain = {
      setValueAtTime(value) { this.value = value; },
      linearRampToValueAtTime(value) { this.value = value; },
      cancelScheduledValues() {},
    };
    gains.push(gain);
    return { gain, connect() {} };
  },
};
const playback = player(context, 1);
const [a, b] = aligned.tracks;
playback.setTracks([a, b, a]);
playback.select(0);
assert.deepEqual(starts.map(s => s.offset), [0, b.offset, 0]);
assert(starts.every(s => s.at === starts[0].at && Math.round(s.length * rate) === rate));
context.currentTime = starts[0].at + 1.25;
playback.select(1);
assert.deepEqual(gains.map(g => g.value), [0, 1, 0]);
playback.select(2);
assert.deepEqual(gains.map(g => g.value), [0, 0, 0.5]);
assert.equal(playback.time(), 0.25);
assert.equal(starts.length, 3);
playback.seek(0.5);
assert.equal(stops.length, 3);
assert.deepEqual(starts.slice(3).map(s => s.offset), [0.5, 0.5 + b.offset, 0.5]);
playback.pause();
assert.equal(stops.length, 6);
assert.equal(playback.time(), 0.5);
console.log('Verified excerpts, bitrate sizes, all 1024 ABX sequences, synchronized playback and levels.');
