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
    import { encodeWav, openWav } from 'granule-mp3';
    const file = await openAsBlob('./input.wav');
    const expected = readFileSync('expected.mp3');
    const match = async blob => assert(expected.equals(Buffer.from(await blob.arrayBuffer())));
    const [one, two] = await Promise.all([encodeWav(file), encodeWav(file)]);
    await match(one);
    await match(two);
    assert.equal(one.type, 'audio/mpeg');
    const wasm = readFileSync(new URL(import.meta.resolve('granule-mp3/granule.wasm')));
    const recording = await openWav(file, await WebAssembly.compile(wasm));
    assert.equal(recording.info.channels, 2);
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
    import { encodeWav } from 'granule-mp3';
    let calls = 0;
    globalThis.fetch = async url => {
      assert.equal(url.href, import.meta.resolve('granule-mp3/granule.wasm'));
      if (++calls === 1) return new Response(null, { status: 404 });
      return new Response(readFileSync(url));
    };
    const file = new Blob([readFileSync('input.wav')]);
    await assert.rejects(encodeWav(file), /404/);
    const outputs = await Promise.all([encodeWav(file), encodeWav(file)]);
    assert.equal(calls, 2);
    for (const mp3 of outputs) {
      assert(readFileSync('expected.mp3').equals(Buffer.from(await mp3.arrayBuffer())));
    }
  `);
  run(process.execPath, ['--conditions=browser', 'browser.mjs']);
  writeFileSync(join(dir, 'types.mts'), `
    import { openWav, encodeWav, type Recording, type EncodeOptions } from 'granule-mp3';
    declare const file: File;
    const options: EncodeOptions = { signal: new AbortController().signal, onProgress: n => n.toFixed(2) };
    const recording: Recording = await openWav(file);
    const blob: Blob = await encodeWav(file, options);
    for await (const chunk of recording.encodeChunks()) new Blob([chunk]);
    // @ts-expect-error Bitrates are numeric.
    await recording.encode({ kbps: '96' });
  `);
  if (process.env.TSC) run(resolve(process.env.TSC), ['--noEmit', '--strict', '--module', 'nodenext',
    '--target', 'es2022', 'types.mts']);
  console.log('Verified the installed npm archive, WASM, Blob output, streaming, cancellation and reuse.');
} finally {
  rmSync(dir, { recursive: true, force: true });
}
