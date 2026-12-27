// SPDX-License-Identifier: LGPL-2.0-or-later
// Run the actual static build under Node. No npm dependencies.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createEncoder, openWav } from '../target/web/encoder.mjs';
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
  const samples = format === 's16' ?
    Int16Array.from({ length: frames * channels }, (_, i) => input.readInt16LE(44 + 2 * i)) :
    Float32Array.from({ length: frames * channels }, (_, i) => format === 'f32' ?
      input.readFloatLE(44 + 4 * i) : input.readIntLE(44 + 3 * i, 3) / 8388608);
  for (const kbps of rates) {
    const progress = [];
    const blob = await wav.encode({ kbps, onProgress: n => progress.push(n) });
    assert.equal(progress.at(-1), 1);
    assert(progress.every((n, i) => n > (progress[i - 1] ?? 0) && n <= 1));
    const data = Buffer.from(await blob.arrayBuffer());
    const encoder = createEncoder(module, { sampleRate: rate, channels, kbps,
      samplesPerChannel: frames, gapless: true });
    const chunks = [];
    for (let i = 0; i < samples.length; i += 127 * channels) {
      chunks.push(encoder.push(samples.subarray(i, i + 127 * channels)));
    }
    chunks.push(encoder.finish());
    assert(Buffer.concat(chunks).equals(data), 'PCM mismatch at ' + [rate, channels, kbps]);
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

async function checkPcm() {
  const options = { sampleRate: 48000, channels: 2, kbps: 320 };
  for (const invalid of [{sampleRate: 44100.5}, {sampleRate: 32000}, {sampleRate: 2 ** 32 + 48000},
    {channels: 3}, {kbps: 65}, {channels: 1}, {kbps: -1}, {gapless: true},
    {samplesPerChannel: 0}, {samplesPerChannel: Number.MAX_SAFE_INTEGER + 1}]) {
    assert.throws(() => createEncoder(module, { ...options, ...invalid }));
  }
  const wav = wave(48000, 2, 'f32', 160001);
  const recording = await openWav(module, new Blob([wav]));
  const raw = Buffer.from(await (await recording.encode({ kbps: 320, gapless: false })).arrayBuffer());
  const samples = new Float32Array(wav.buffer, wav.byteOffset + 44, 160001 * 2);
  const planes = [0, 1].map(c => samples.filter((_, i) => i % 2 === c));
  const audio = { sampleRate: 48000, numberOfChannels: 2, length: samples.length / 2,
    getChannelData: c => planes[c] };
  const enc = createEncoder(module, options);
  for (const bad of [null, [], new Uint8Array(4), new Float64Array(4), new Int16Array(3),
    { ...audio, numberOfChannels: 1 }, { ...audio, sampleRate: 44100 },
    { ...audio, length: 10 }, new Float32Array([0, Infinity])]) {
    assert.throws(() => enc.push(bad));
  }
  const last = samples.at(-1);
  samples[samples.length - 1] = NaN;
  assert.throws(() => enc.push(samples), /finite/);
  samples[samples.length - 1] = last;
  const first = enc.push(audio);
  const tail = enc.finish();
  assert(first.length && tail.length > 48000, 'Expected streaming output and a large final drain');
  assert(Buffer.concat([first, tail]).equals(raw));
  const exact = createEncoder(module, { ...options, samplesPerChannel: audio.length });
  assert.throws(() => exact.push(new Float32Array(samples.length + 2)), /Too many/);
  assert(Buffer.concat([exact.push(samples), exact.finish()]).equals(raw));
  const short = createEncoder(module, { ...options, samplesPerChannel: 2 });
  short.push(new Int16Array(2));
  assert.throws(() => short.finish(), /Incomplete/);
  assert.throws(() => short.finish(), /closed/);
  const aborted = new AbortController();
  const stopped = createEncoder(module, { ...options, signal: aborted.signal });
  stopped.push(samples.subarray(0, 256));
  aborted.abort();
  assert.throws(() => stopped.finish(), { name: 'AbortError' });
  assert.throws(() => createEncoder(module, { ...options, signal: aborted.signal }), { name: 'AbortError' });
  const cancelled = createEncoder(module, options);
  cancelled.cancel();
  cancelled.cancel();
  assert.throws(() => cancelled.push(samples), /closed/);

  // The WASM entry points must enforce the same limits without the JS wrapper.
  const api = new WebAssembly.Instance(module).exports;
  const start = () => api.granule_start_pcm(48000, 2, 96, 0n, false);
  assert(api.granule_push_pcm(4, 2) < 0);
  for (const [bytes, width] of [[4, 3], [2, 2], [4, 4], [api.granule_capacity() + 4, 2]]) {
    assert.equal(start(), 0);
    assert(api.granule_push_pcm(bytes, width) < 0);
    assert(api.granule_finish() < 0);
  }
  assert.equal(start(), 0);
  assert(api.granule_push(4) < 0);
  assert(api.granule_start_pcm(48000, 2, 96, 0n, true) < 0);
  assert(api.granule_start_pcm(48000, 2, 96, 1n, false) === 0);
  assert(api.granule_push_pcm(8, 2) < 0);
}

async function checkMetadata() {
  const input = wave(96000, 1, 's16', 96001);
  const wav = await openWav(module, new Blob([input]));
  const pcm = new Int16Array(input.buffer, input.byteOffset + 44, 96001);
  const config = { sampleRate: 96000, channels: 1 };
  const chapters = [{ startMs: 0, title: 'Intro' }, { startMs: 503, title: 'Über 🎧' }];
  const fields = {
    title: 'Episode 42', album: 'Show', artist: 'Zoë', year: '2026', genre: 'Speech',
    track: '2/5', episodeId: 'item:42', feedUrl: 'https://example.org/rss',
    description: 'Podcast 🎙️ '.repeat(20), category: 'Arts', keywords: 'one,two'
  };
  const options = Object.entries(fields).flatMap(([key, value]) => [
    '--' + key.replace(/[A-Z]/g, letter => '-' + letter.toLowerCase()), value
  ]);
  const art = join(directory, 'cover.bin');
  for (const [codec, gapless] of [['png', false], ['mjpeg', true]]) {
    const cover = execFileSync('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'color=red:s=64x64',
      '-frames:v', '1', '-threads', '1', '-c:v', codec, '-f', 'image2pipe', '-']);
    writeFileSync(art, cover);
    const metadata = { ...fields, chapters, cover: new Blob([cover]) };
    const plain = Buffer.from(await (await wav.encode({ gapless })).arrayBuffer());
    const parts = [];
    for await (const chunk of wav.encodeChunks({ gapless, metadata })) parts.push(Buffer.from(chunk));
    const [tag, ...audio] = parts;
    assert.equal(tag.toString('ascii', 0, 3), 'ID3');
    assert.equal(tag[3], 4);
    assert.equal(tag.length, 10 + tag.subarray(6, 10).reduce((n, b) => 128 * n + b, 0));
    assert(Buffer.concat(audio).equals(plain), 'Tags changed the MP3 payload');
    const native = execFileSync('target/release/granule', ['--serial', ...options, '--cover', art,
      '--chapter', '0', 'Intro', '--chapter', '0.503', chapters[1].title, '-', '-'], { input });
    assert(native.subarray(0, tag.length).equals(tag), 'ID3 bytes differ from the CLI');
    const encoder = createEncoder(module, { ...config, samplesPerChannel: pcm.length, gapless,
      metadata: { ...metadata, cover } });
    assert.equal(encoder.push(new Int16Array()).length, 0);
    assert.throws(() => encoder.push(new Float32Array([NaN])), /finite/);
    const result = Buffer.concat([encoder.push(pcm.subarray(0, 1)),
      encoder.push(pcm.subarray(1)), encoder.finish()]);
    assert(result.equals(Buffer.concat(parts)), 'WAV and PCM tags or audio differ');
    writeFileSync(path, result);
    const probe = JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-show_chapters',
      '-show_streams', '-of', 'json', path]));
    const pictures = probe.streams.filter(s => s.disposition.attached_pic);
    assert.deepEqual(pictures.map(s => s.codec_name), [codec]);
    assert.deepEqual(probe.chapters.map(c => [
      Math.round(c.start_time * 1000), Math.round(c.end_time * 1000), c.tags.title
    ]), [[0, 503, 'Intro'], [503, 1001, chapters[1].title]]);
    const decoded = execFileSync('ffmpeg', ['-v', 'error', '-xerror', '-i', path,
      '-map', '0:a', '-f', 's16le', '-']);
    if (gapless) assert.equal(decoded.length, 48001 * 2);
    // Force memory growth beyond the WAV/PCM input region. Use a subview
    // and check the full image and the very next untagged recording.
    const padded = Buffer.alloc(16 * 1024 * 1024 + 2).subarray(1, -1);
    cover.copy(padded);
    cover.subarray(-12).copy(padded, padded.length - 12);
    const large = Buffer.from(await (await wav.encode({ gapless, metadata: { cover: padded } })).arrayBuffer());
    assert(large.subarray(-plain.length).equals(plain));
    assert(large.subarray(-plain.length - padded.length, -plain.length).equals(padded));
    assert(Buffer.from(await (await wav.encode({ gapless, metadata: {} })).arrayBuffer()).equals(plain));
  }

  const live = createEncoder(module, { ...config, metadata: { podcast: true, title: 'Live' } });
  assert(Buffer.concat([live.push(pcm), live.finish()]).includes('PCST'));
  assert.throws(() => createEncoder(module, { ...config, metadata: { chapters } }), /samplesPerChannel/);
  const many = Array.from({ length: 255 }, (_, startMs) => ({ startMs, title: 'Part' }));
  assert((await wav.encode({ metadata: { chapters: many } })).size > 0);
  for (const metadata of [
    null, { year: '20' }, { feedUrl: 'file:///local' }, { title: 'a\0b' }, { artist: '\ud800' },
    { podcast: 'true' }, { title: 'ü'.repeat(530000) }, { cover: 'url' }, { cover: new Uint8Array(4) },
    { cover: new Blob([new Uint8Array(16 * 1024 * 1024 + 1)]) },
    { chapters: [...many, many[0]] }, { chapters: chapters.slice().reverse() },
    { chapters: [chapters[0], chapters[0]] }, { chapters: [{ startMs: 0, title: ' ' }] },
    ...[-1, 0.1, 1001, 2 ** 32].map(startMs => ({ chapters: [{ startMs, title: 'Bad' }] }))
  ]) {
    await assert.rejects(wav.encodeChunks({ metadata }).next());
  }
  const controller = new AbortController();
  const iterator = wav.encodeChunks({ metadata: fields, signal: controller.signal });
  assert.equal((await iterator.next()).value[0], 73);
  controller.abort();
  await assert.rejects(iterator.next(), { name: 'AbortError' });
  assert.equal((await wav.encode()).size, (await wav.encode({ metadata: {} })).size);

  const { exports: api } = new WebAssembly.Instance(module);
  assert.equal(api.granule_tag_input(-1), 0);
  assert(api.granule_tag_input(5));
  assert(api.granule_id3(6, false, 48000, 1n) < 0);
  assert(api.granule_id3(5, false, 48000, 1n) < 0, 'Metadata must be consumed after failure');
  console.log('Verified ID3 against the CLI, PNG/JPEG covers, chapters and unchanged WAV/PCM audio.');
}

try {
  await checkMetadata();
  await checkPcm();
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
  console.log('Verified WAV and PCM byte identity for 48 CBR profiles, 24-bit and float resampling, gapless trim, replay and input errors.');
} finally {
  rmSync(directory, { recursive: true, force: true });
}

await import('./check-recording.mjs');
await import('./check-recording-store.mjs');
