// SPDX-License-Identifier: LGPL-2.0-or-later
// Exercise the built worklet and module worker on separate threads. Replace
// only the browser host APIs so CI needs neither a microphone nor a server.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { MessageChannel, Worker, isMainThread, parentPort } from 'node:worker_threads';
import { createEncoder } from '../target/web/encoder.mjs';

const wasm = readFileSync(new URL('../target/web/granule.wasm', import.meta.url));

if (!isMainThread) {
  globalThis.self = globalThis;
  globalThis.postMessage = data => parentPort.postMessage(data);
  globalThis.fetch = async path => {
    assert.equal(path, './granule.wasm');
    return new Response(wasm);
  };
  await import('../target/web/record-worker.mjs');
  parentPort.on('message', data => self.onmessage({ data }));
} else {
  let Capture;
  globalThis.AudioWorkletProcessor = class {
    constructor(port) { this.port = port; }
  };
  globalThis.registerProcessor = (name, processor) => {
    assert.equal(name, 'granule-capture');
    Capture = processor;
  };
  await import('../target/web/capture-worklet.mjs');
  delete globalThis.registerProcessor;
  delete globalThis.AudioWorkletProcessor;

  const module = new WebAssembly.Module(wasm);
  async function check(length, kbps, gapless) {
    const options = { sampleRate: 48000, channels: 1, kbps, gapless };
    const pcm = Float32Array.from({ length }, (_, i) => 0.5 * Math.sin(i * 0.13));
    const { port1, port2 } = new MessageChannel();
    const capture = new Capture(port1);
    const worker = new Worker(new URL(import.meta.url));
    const message = async () => (await once(worker, 'message', { signal: AbortSignal.timeout(15000) }))[0];
    try {
      worker.postMessage({ type: 'init', options });
      assert.deepEqual(await message(), { type: 'ready' });
      worker.postMessage({ type: 'connect', port: port2 }, [port2]);
      assert(capture.process([[]]));
      for (let i = 0; i < length; i += 128) {
        assert(capture.process([[pcm.subarray(i, i + 128)]]));
        if ((i + 128) % 2048 === 0 && i + 128 <= length) {
          const level = await message();
          assert.equal(level.type, 'level');
          assert.equal(level.samples, i + 128);
          assert(level.peak > 0.49 && level.peak <= 0.5);
        }
      }
      worker.postMessage({ type: 'stop' });
      if (length % 2048) assert.equal((await message()).samples, length);
      const result = await message();
      assert.equal(capture.process([[]]), false);
      if (!length) {
        assert.equal(result.type, 'error');
        assert.match(result.message, /No audio/);
        return;
      }
      assert.equal(result.type, 'done', result.message);
      assert.equal(result.samples, length);
      assert.equal(result.mp3.type, 'audio/mpeg');
      assert(result.levels.length > 0 && result.levels.length <= 360);
      const reference = createEncoder(module, { ...options, samplesPerChannel: length });
      const expected = Buffer.concat([reference.push(pcm), reference.finish()]);
      assert(Buffer.from(await result.mp3.arrayBuffer()).equals(expected), 'Recording bytes differ from PCM encoding');
    } finally {
      port1.close();
      await worker.terminate();
    }
  }

  await check(0, 96, true);
  await check(128, 32, true);
  await check(8192, 64, false);
  await check(361 * 2048 + 128, 160, true);

  const events = [];
  const stalled = new Capture({ postMessage: value => events.push(value) });
  const input = [[new Float32Array(2048)]];
  for (let i = 0; i < 32; i++) assert(stalled.process(input));
  assert.equal(stalled.process(input), false);
  assert.equal(events.at(-1), 'overrun');
  console.log('Verified microphone capture, partial blocks, bounded queue and byte-identical MP3 export.');
}
