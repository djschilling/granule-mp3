// SPDX-License-Identifier: LGPL-2.0-or-later
// Exercise the built worklet and module worker on separate threads. Replace
// only the browser host APIs so CI needs neither a microphone nor a server.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { MessageChannel, Worker, isMainThread, parentPort } from 'node:worker_threads';
import { createEncoder } from '../target/web/encoder.mjs';
import { record } from '../target/web/recorder.mjs';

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
  async function check(length, kbps, gapless, metadata, live = false) {
    const options = { sampleRate: 48000, channels: 1, kbps, gapless, metadata };
    const pcm = Float32Array.from({ length }, (_, i) => 0.5 * Math.sin(i * 0.13));
    const { port1, port2 } = new MessageChannel();
    const capture = new Capture(port1);
    const worker = new Worker(new URL(import.meta.url));
    const message = async () => (await once(worker, 'message', { signal: AbortSignal.timeout(15000) }))[0];
    try {
      worker.postMessage({ type: 'init', options });
      assert.equal((await message()).type, 'ready');
      worker.postMessage({ type: 'connect', port: port2 }, [port2]);
      assert(capture.process([[]]));
      for (let i = 0; i < length; i += 128) {
        assert(capture.process([[pcm.subarray(i, i + 128)]]));
        if ((i + 128) % 2048 === 0 && i + 128 <= length) {
          const level = await message();
          assert.equal(level.type, 'level');
          assert.equal(level.samples, i + 128);
          assert(level.peak > 0.49 && level.peak <= 0.5);
          if (live && level.samples === 2048) {
            worker.postMessage({ type: 'chapter' });
            assert.deepEqual(await message(), { type: 'chapter', count: 1, startMs: 42 });
            options.metadata = { chapters: [{ startMs: 42, title: 'Chapter 1' }] };
          }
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
  await check(48000 * 4 + 17, 32, true, undefined, true);
  for (const gapless of [true, false]) {
    await check(8193, 64, gapless, { title: 'Live', episodeId: '1',
      chapters: [{ startMs: 0, title: 'Intro' }, { startMs: 170, title: 'End' }] });
  }
  await check(361 * 2048 + 128, 160, true);

  const events = [];
  const stalled = new Capture({ postMessage: value => events.push(value) });
  const input = [[new Float32Array(2048)]];
  for (let i = 0; i < 32; i++) assert(stalled.process(input));
  assert.equal(stalled.process(input), false);
  assert.equal(events.at(-1), 'overrun');
  // Drive the session controller through a real worklet port and worker.
  // A mobile interruption can arrive with a partial block still in flight.
  let context, capture, track;
  const host = {
    window: globalThis, isSecureContext: true,
    navigator: { mediaDevices: { getUserMedia: async () => ({ getTracks: () => [track], getAudioTracks: () => [track] }) } },
    AudioContext: class {
      constructor({ sampleRate }) {
        context = this;
        this.sampleRate = sampleRate;
        this.state = 'running';
        this.audioWorklet = { async addModule() {} };
      }
      async resume() {}
      async close() { this.state = 'closed'; }
      createMediaStreamSource() { return { connect: node => node, disconnect() {} }; }
    },
    AudioWorkletNode: class {
      constructor() {
        const { port1, port2 } = new MessageChannel();
        capture = new Capture(port1);
        this.port = port2;
      }
      connect() {}
      disconnect() { capture.port.close(); }
    },
    Worker: class extends Worker {
      constructor() {
        super(new URL(import.meta.url));
        this.on('message', data => this.onmessage({ data }));
      }
    },
  };
  const saved = Object.getOwnPropertyDescriptors(globalThis);
  try {
    Object.defineProperties(globalThis, Object.getOwnPropertyDescriptors(host));
    const pcm = Float32Array.from({ length: 2048 + 128 }, (_, i) => Math.sin(i / 10));
    const options = { kbps: 96, gapless: true };
    const reference = createEncoder(module, { ...options, sampleRate: 48000, channels: 1, samplesPerChannel: pcm.length });
    const expected = Buffer.concat([reference.push(pcm), reference.finish()]);
    for (const reason of ['stop', 'suspended', 'interrupted', 'ended']) {
      track = { readyState: 'live', stop() { this.readyState = 'ended'; } };
      const result = await new Promise((resolve, reject) => {
        const session = record(options, event => {
          if (event.type === 'started') {
            for (let i = 0; i < pcm.length; i += 128) capture.process([[pcm.subarray(i, i + 128)]]);
          } else if (event.type === 'level') {
            if (reason === 'stop') session.stop();
            else if (reason === 'ended') track.onended();
            else {
              context.state = reason;
              context.onstatechange();
            }
            // A second event during finalization must not change the result.
            track.onended();
          } else if (event.type === 'done') resolve(event);
          else if (event.type === 'error') reject(new Error(event.message));
        });
      });
      assert.equal(track.readyState, 'ended');
      assert.equal(context.state, 'closed');
      assert.equal(result.interrupted, reason !== 'stop');
      assert.equal(result.samples, pcm.length);
      assert.deepEqual(Buffer.from(await result.mp3.arrayBuffer()), expected);
    }
  } finally {
    for (const key of Object.keys(host)) {
      if (saved[key]) Object.defineProperty(globalThis, key, saved[key]);
      else delete globalThis[key];
    }
  }
  console.log('Verified microphone capture, interruptions, partial blocks, bounded queue and byte-identical MP3 export.');
}
