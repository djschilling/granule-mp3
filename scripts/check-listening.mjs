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

// Wrap the same samples in RF64. Excerpts should remain ordinary RIFF WAV
// files even if the full recording uses 64-bit sizes.
const riff = Buffer.from(await wav.arrayBuffer());
const ds64 = Buffer.alloc(36);
ds64.write('ds64');
ds64.writeUInt32LE(28, 4);
ds64.writeBigUInt64LE(BigInt(riff.length + 36 - 8), 8);
ds64.writeBigUInt64LE(BigInt(info.bytes), 16);
ds64.writeBigUInt64LE(BigInt(info.bytes / info.stride), 24);
riff.write('RF64');
riff.writeUInt32LE(0xffffffff, 4);
riff.writeUInt32LE(0xffffffff, info.offset - 4);
const rf64 = new Blob([riff.subarray(0, 12), ds64, riff.subarray(12)]);
const large = await openWav(module, rf64);
assert.equal(large.info.bytes, info.bytes);
assert.equal(large.info.offset, info.offset + 36);
const section = await excerpt(rf64, large.info, 4);
assert.equal(await section.clip.slice(0, 4).text(), 'RIFF');
const short = await openWav(module, section.clip);
const encode = async source => (await source.encode()).arrayBuffer();
assert.deepEqual(await encode(short), await encode(sliced));
assert.deepEqual(await encode(large), await encode(await openWav(module, wav)));
await assert.rejects(openWav(module, rf64.slice(0, -1)), /Truncated/);

// Probe a 64-bit length without allocating a multi-gigabyte fixture.
const prefix = Buffer.from(await rf64.slice(0, large.info.offset).arrayBuffer());
const headerOnly = bytes => {
  prefix.writeBigUInt64LE(BigInt(bytes + prefix.length - 8), 20);
  prefix.writeBigUInt64LE(BigInt(bytes), 28);
  prefix.writeBigUInt64LE(BigInt(bytes / info.stride), 36);
  return {
    stat: async () => ({ size: bytes + prefix.length }),
    async read(buffer, offset, length, position) {
      assert.equal(position, 0);
      buffer.set(prefix, offset);
      return { bytesRead: length };
    }
  };
};
const beyond = 2 ** 32 + 4096;
const probed = await openWav(module, headerOnly(beyond));
assert.equal(probed.info.bytes, beyond);
assert.equal(probed.duration, beyond / info.stride / info.rate);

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
console.log('Verified RIFF and RF64 excerpts, bitrate sizes, all 1024 ABX sequences, synchronized playback and levels.');
