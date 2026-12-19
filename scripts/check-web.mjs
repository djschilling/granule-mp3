// SPDX-License-Identifier: LGPL-2.0-or-later
// Run the actual static build under Node. No npm dependencies.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { openWav } from '../target/web/encoder.mjs';
import { sample } from '../target/web/sample.mjs';

const module = new WebAssembly.Module(readFileSync('target/web/granule.wasm'));
assert.deepEqual(WebAssembly.Module.imports(module), []);
const directory = mkdtempSync(join(tmpdir(), 'granule-web-'));
const path = join(directory, 'audio.mp3');

function wave(rate, channels, format, frames) {
  const width = { s16: 2, s24: 3, f32: 4 }[format];
  const stride = channels * width;
  const buffer = Buffer.alloc(44 + frames * stride);
  buffer.write('RIFF');
  buffer.writeUInt32LE(buffer.length - 8, 4);
  buffer.write('WAVEfmt ', 8);
  buffer.writeUInt32LE(16, 16);
  buffer.writeUInt16LE(format === 'f32' ? 3 : 1, 20);
  buffer.writeUInt16LE(channels, 22);
  buffer.writeUInt32LE(rate, 24);
  buffer.writeUInt32LE(rate * stride, 28);
  buffer.writeUInt16LE(stride, 32);
  buffer.writeUInt16LE(width * 8, 34);
  buffer.write('data', 36);
  buffer.writeUInt32LE(buffer.length - 44, 40);
  for (let i = 0; i < frames * channels; i++) {
    const tone = channels === 2 && i % 2 ? 733 : 440;
    const value = 0.6 * Math.sin(2 * Math.PI * tone * Math.floor(i / channels) / rate);
    const offset = 44 + i * width;
    if (format === 'f32') buffer.writeFloatLE(value, offset);
    else buffer.writeIntLE(Math.round(value * 2 ** (width * 8 - 1)), offset, width);
  }
  return buffer;
}

async function check(rate, channels, format, frames, rates) {
  const input = wave(rate, channels, format, frames);
  const wav = await openWav(module, new Blob([input]));
  assert.equal(wav.info.format, format);
  assert.equal(wav.duration, frames / rate);
  const outputRate = rate === 44100 || rate === 88200 ? 44100 : 48000;
  assert.equal(wav.info.outputRate, outputRate);
  const count = Math.ceil(frames * outputRate / rate);
  for (const kbps of rates) {
    const progress = [];
    const blob = await wav.encode({ kbps, onProgress: n => progress.push(n) });
    assert.equal(progress.at(-1), 1);
    assert(progress.every((n, i) => n > (progress[i - 1] ?? 0) && n <= 1));
    const data = Buffer.from(await blob.arrayBuffer());
    const native = execFileSync('target/release/granule', ['--serial', '--gapless', '-b', String(kbps), '-', '-'], { input });
    assert.equal(data.length, native.length);
    const offset = channels === 1 ? 21 : 36;
    assert.equal(data.toString('ascii', offset, offset + 4), 'Info');
    assert(data.subarray(0, offset + 156).equals(native.subarray(0, offset + 156)));
    writeFileSync(path, data);
    const decoded = execFileSync('ffmpeg', ['-v', 'error', '-xerror', '-i', path, '-f', 's16le', '-']);
    assert.equal(decoded.length, 2 * channels * count);
    // Check amplitude, channel layout and alignment independently of the native MP3.
    for (let c = 0; c < channels; c++) {
      let sum = 0;
      for (let i = 0; i < count; i++) {
        const sample = decoded.readInt16LE(2 * (i * channels + c));
        sum += sample * Math.sin(2 * Math.PI * (c ? 733 : 440) * i / outputRate);
      }
      assert(sum / count > 3000, 'Missing or shifted tone at ' + [rate, channels, kbps, c]);
    }
  }
}

try {
  for (const hz of [44100, 48000]) {
    const mono = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160];
    await check(hz, 1, 's16', 16807, mono);
    await check(hz, 2, 's16', 16807, [...mono, 192, 224, 256, 320]);
  }
  await check(88200, 1, 's24', 124711, [64]);
  await check(96000, 2, 'f32', 152091, [96]);
  const demo = await openWav(module, sample());
  const first = Buffer.from(await (await demo.encode()).arrayBuffer());
  const second = Buffer.from(await (await demo.encode({ gapless: false })).arrayBuffer());
  assert(first.length > second.length && first.subarray(-second.length).equals(second));
  await assert.rejects(openWav(module, new Blob(['not a WAV recording'])));
  const bad = wave(48000, 1, 'f32', 100);
  await assert.rejects(openWav(module, new Blob([bad.subarray(0, -1)])), /Truncated/);
  bad.writeFloatLE(NaN, 44);
  const invalid = await openWav(module, new Blob([bad]));
  await assert.rejects(invalid.encode({ kbps: 320 }), /bitrate/);
  await assert.rejects(invalid.encode(), /finite/);
  console.log('Verified 48 CBR profiles, 24-bit and float resampling, gapless trim, replay and input errors.');
} finally {
  rmSync(directory, { recursive: true, force: true });
}
