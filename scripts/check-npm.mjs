// SPDX-License-Identifier: LGPL-2.0-or-later
// Install the packed artifact offline, outside the workspace. Test the public
// exports and compare the MP3 bytes to those of the standalone web build.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { openWav } from '../target/web/encoder.mjs';
import { sample } from '../target/web/sample.mjs';

const pkg = JSON.parse(readFileSync('target/npm/package.json'));
const tarball = resolve('target/npm', pkg.name + '-' + pkg.version + '.tgz');
const dir = mkdtempSync(join(tmpdir(), 'granule-npm-'));
const run = (bin, args) => execFileSync(bin, args, { cwd: dir, stdio: 'inherit' });

try {
  writeFileSync(join(dir, 'package.json'), '{"private":true,"type":"module"}');
  run('npm', ['install', '--ignore-scripts', '--no-fund', '--no-audit', '--offline', tarball]);
  const installed = join(dir, 'node_modules', pkg.name);
  for (const name of ['granule.wasm', 'COPYING.txt', 'LICENSING.md', 'NOTICE.md', 'source.tar.gz']) {
    assert(readFileSync(join(installed, name)).equals(readFileSync(join('target/web', name))), name);
  }
  const wav = sample();
  const module = new WebAssembly.Module(readFileSync('target/web/granule.wasm'));
  const recording = await openWav(module, wav);
  writeFileSync(join(dir, 'input.wav'), new Uint8Array(await wav.arrayBuffer()));
  writeFileSync(join(dir, 'expected.mp3'), new Uint8Array(await (await recording.encode()).arrayBuffer()));
  writeFileSync(join(dir, 'test.mjs'), `
    import assert from 'node:assert/strict';
    import { openAsBlob, readFileSync } from 'node:fs';
    import { open } from 'node:fs/promises';
    import { createEncoder, encodeWav, openWav } from 'granule-mp3';
    const file = await openAsBlob('./input.wav');
    const expected = readFileSync('expected.mp3');
    const match = async blob => assert(expected.equals(Buffer.from(await blob.arrayBuffer())));
    const [one, two] = await Promise.all([encodeWav(file), encodeWav(file)]);
    await match(one);
    await match(two);
    const handle = await open('input.wav', 'r');
    try {
      await match(await encodeWav(handle));
      const partial = {
        stat: () => handle.stat(),
        read: (buf, off, len, pos) => handle.read(buf, off, Math.min(8192, len), pos)
      };
      await match(await (await openWav(partial)).encode());
      await assert.rejects(openWav({ ...partial, read: async () => ({ bytesRead: 0 }) }), /Truncated/);
      // Positional reads leave the caller's file position untouched.
      const magic = Buffer.alloc(4);
      await handle.read(magic);
      assert.equal(magic.toString(), 'RIFF');
    } finally {
      await handle.close();
    }
    assert.equal(one.type, 'audio/mpeg');
    const wasm = readFileSync(new URL(import.meta.resolve('granule-mp3/granule.wasm')));
    const recording = await openWav(file, await WebAssembly.compile(wasm));
    assert.equal(recording.info.channels, 2);
    const options = { sampleRate: 44100, channels: 2 };
    const pcm = new Int16Array(await file.arrayBuffer(), 44);
    const raw = Buffer.from(await (await recording.encode({ gapless: false })).arrayBuffer());
    const [live, known] = await Promise.all([
      createEncoder(options),
      createEncoder({ ...options, gapless: true, samplesPerChannel: pcm.length / 2 },
        await WebAssembly.compile(wasm))
    ]);
    const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64');
    const metadata = { title: 'Test 🎧', description: 'Episode', cover: png,
      chapters: [{ startMs: 0, title: 'Intro' }, { startMs: 100, title: 'Story' }] };
    const tagged = Buffer.from(await (await encodeWav(file, { metadata })).arrayBuffer());
    assert(tagged.includes(png) && tagged.includes('PCST') && tagged.includes('CHAP'));
    assert(tagged.subarray(-expected.length).equals(expected));
    const withCover = await createEncoder({ ...options, samplesPerChannel: pcm.length / 2,
      gapless: true, metadata: { ...metadata, cover: new File([png], 'cover.png') } });
    assert(Buffer.concat([withCover.push(pcm), withCover.finish()]).equals(tagged));
    await assert.rejects(createEncoder({ ...options, metadata }), /samplesPerChannel/);
    await assert.rejects(createEncoder({ ...options, metadata: { cover: new Blob(['bad']) } }), /JPEG/);
    const frames = [];
    // Vary block size and switch representations without changing sample values.
    const sizes = [1, 128, 1151, 1152, 1153, 4097, 16385];
    for (let i = 0, j = 0; i < pcm.length; j++) {
      const part = pcm.subarray(i, i + 2 * sizes[j % sizes.length]);
      const output = live.push(j % 2 ? Float32Array.from(part, x => x / 32768) : part);
      assert(output instanceof Uint8Array);
      if (output.length) frames.push(output);
      i += part.length;
    }
    assert(frames.length > 1, 'Expected incremental output before finish');
    const tail = live.finish();
    assert(tail.length);
    assert(Buffer.concat([...frames, tail]).equals(raw));
    assert.throws(() => live.finish(), /closed/);
    assert.throws(() => live.push(pcm), /closed/);
    assert.equal(known.push(new Int16Array()).length, 0);
    // One call exceeds the WebAssembly input capacity.
    assert(Buffer.concat([known.push(pcm), known.finish()]).equals(expected));
    const chunks = [];
    for await (const chunk of recording.encodeChunks()) chunks.push(chunk);
    assert(chunks.length > 2);
    assert(Buffer.concat(chunks).equals(expected));
    for await (const chunk of recording.encodeChunks()) {
      await assert.rejects(recording.encode(), /in progress/);
      break;
    }
    const controller = new AbortController();
    await assert.rejects(recording.encode({ signal: controller.signal,
      onProgress: () => controller.abort() }), { name: 'AbortError' });
    await assert.rejects(encodeWav(file, { signal: controller.signal }), { name: 'AbortError' });
    await assert.rejects(recording.encode({ kbps: 65 }), /bitrate/);
    await assert.rejects(openWav(new Blob(['bad'])));
    await match(await recording.encode());
  `);
  run(process.execPath, ['test.mjs']);
  // Exercise the browser export and the module-relative URL without a server.
  writeFileSync(join(dir, 'browser.mjs'), `
    import assert from 'node:assert/strict';
    import { readFileSync } from 'node:fs';
    import { createEncoder, encodeWav } from 'granule-mp3';
    let calls = 0;
    globalThis.fetch = async url => {
      assert.equal(url.href, import.meta.resolve('granule-mp3/granule.wasm'));
      if (++calls === 1) return new Response(null, { status: 404 });
      return new Response(readFileSync(url));
    };
    const file = new Blob([readFileSync('input.wav')]);
    await assert.rejects(encodeWav(file), /404/);
    const outputs = await Promise.all([encodeWav(file), encodeWav(file)]);
    const pcm = new Int16Array(await file.arrayBuffer(), 44);
    const encoder = await createEncoder({ sampleRate: 44100, channels: 2,
      gapless: true, samplesPerChannel: pcm.length / 2 });
    const output = Buffer.concat([encoder.push(pcm), encoder.finish()]);
    assert(output.equals(readFileSync('expected.mp3')));
    const metadata = { podcast: true, title: 'Live', chapters: [{ startMs: 0, title: 'Episode' }] };
    const tagged = await createEncoder({ sampleRate: 44100, channels: 2, gapless: true,
      samplesPerChannel: pcm.length / 2, metadata });
    const data = Buffer.concat([tagged.push(pcm), tagged.finish()]);
    assert(data.includes('CTOC') && data.subarray(-output.length).equals(output));
    assert(data.equals(Buffer.from(await (await encodeWav(file, { metadata })).arrayBuffer())));
    assert.equal(calls, 2);
    for (const mp3 of outputs) {
      assert(readFileSync('expected.mp3').equals(Buffer.from(await mp3.arrayBuffer())));
    }
  `);
  run(process.execPath, ['--conditions=browser', 'browser.mjs']);
  writeFileSync(join(dir, 'types.mts'), `
    import { openWav, encodeWav, createEncoder, type Recording, type Metadata, type EncodeOptions, type PcmEncoder } from 'granule-mp3';
    declare const file: File;
    const metadata: Metadata = { title: 'Episode', episodeId: 'ep1', feedUrl: 'https://example.org/rss',
      cover: file, chapters: [{ startMs: 0, title: 'Chapter' }] as const };
    const options: EncodeOptions = { metadata, signal: new AbortController().signal, onProgress: n => n.toFixed(2) };
    const recording: Recording = await openWav(file);
    declare const handle: import('granule-mp3').WavFileHandle;
    await openWav(handle);
    await encodeWav(handle, options);
    const blob: Blob = await encodeWav(file, options);
    for await (const chunk of recording.encodeChunks()) new Blob([chunk]);
    const stream: PcmEncoder = await createEncoder({ sampleRate: 48000, channels: 2 });
    await createEncoder({ sampleRate: 48000, channels: 1, samplesPerChannel: 48000,
      metadata: { ...metadata, cover: new Uint8Array(64) } });
    // @ts-expect-error Covers are local data.
    await encodeWav(file, { metadata: { cover: 'art.png' } });
    // @ts-expect-error Chapter starts use numeric milliseconds.
    await encodeWav(file, { metadata: { chapters: [{ startMs: '1:00', title: 'Intro' }] } });
    declare const audio: AudioBuffer;
    new Blob([stream.push(audio), stream.push(new Int16Array(32)),
      stream.push(new Float32Array(2)), stream.finish()]);
    stream.cancel();
    // @ts-expect-error Byte buffers are not typed samples.
    stream.push(new Uint8Array(4));
    // @ts-expect-error The input channel count is required.
    await createEncoder({ sampleRate: 48000 });
    // @ts-expect-error Bitrates are numeric.
    await recording.encode({ kbps: '96' });
  `);
  if (process.env.TSC) run(resolve(process.env.TSC), ['--noEmit', '--strict', '--module', 'nodenext',
    '--target', 'es2022', 'types.mts']);
  console.log('Verified the installed npm archive, WASM, ID3 tags, Blob output, WAV and PCM streaming, cancellation and reuse.');
} finally {
  rmSync(dir, { recursive: true, force: true });
}
