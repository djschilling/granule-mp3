// SPDX-License-Identifier: LGPL-2.0-or-later
// Simulate failure points that are hard to trigger on real user files.
import assert from 'node:assert/strict';
import { clock } from '../target/web/format.mjs';
import { discardRecording, openOutput, recordingId, recoverRecordings } from '../target/web/recording-store.mjs';

assert.equal(clock(3605), '1:00:05');
const options = { kbps: 96, sampleRate: 48000, offset: 288 };
const block = new Uint8Array(42 * 288).fill(17);
const prefix = new Uint8Array(288).fill(42);
const contents = async blob => Buffer.from(await blob.arrayBuffer());
const expected = Buffer.concat([prefix, block, block]);

// Model a transactional file. Writes are invisible until close.
function fileHandle() {
  let file = new File([], 'output.mp3');
  return {
    getFile: async () => file,
    createWritable: async () => {
      let staged = new Blob();
      return {
        async write(value) {
          const { position = 0, data = value } = value;
          const before = staged.slice(0, position);
          const gap = new Uint8Array(position - before.size);
          staged = new Blob([before, gap, data, staged.slice(position + (data.size ?? data.length))]);
        },
        async close() { file = new File([staged], file.name); },
        async abort() { staged = null; },
      };
    },
  };
}

const destination = fileHandle();
const direct = await openOutput({ ...options, destination });
await direct.write(block);
assert.equal(direct.status.written, block.length);
assert.equal((await destination.getFile()).size, 0);
await direct.write(block, true);
assert.deepEqual(await contents((await direct.finish(prefix)).mp3), expected);
await assert.rejects(openOutput({ ...options, destination }), /empty MP3/);
const cancelled = fileHandle();
const sink = await openOutput({ ...options, destination: cancelled });
await sink.write(block);
await sink.abort();
assert.equal((await cancelled.getFile()).size, 0);

// One private directory, with an exclusive lock and a short final write.
const id = recordingId(options.kbps);
let locked = false;
let audio = new Blob();
let header;
let short = false;
const directory = {
  kind: 'directory',
  async getFileHandle(name, { create } = {}) {
    if (name === 'audio') return {
      async getFile() { return audio; },
      async createSyncAccessHandle() {
        return {
          write(data, { at }) {
            assert.equal(at, audio.size);
            const bytes = short ? data.slice(0, 301) : data;
            audio = new Blob([audio, bytes]);
            return bytes.length;
          },
          flush() {}, close() {},
        };
      },
    };
    if (create) header = fileHandle();
    if (!header) throw new DOMException('Missing header', 'NotFoundError');
    return header;
  },
};
const entries = new Map([[id, directory]]);
const dir = { getDirectoryHandle: async key => entries.get(key), entries: () => entries.entries(),
  async removeEntry(key) { entries.delete(key); } };
const navigator = {
  storage: { getDirectory: async () => ({ getDirectoryHandle: async () => dir }) },
  locks: {
    async request(name, options, action) {
      if (options.ifAvailable) return action(locked ? null : {});
      assert(!locked);
      locked = true;
      try { return await options({}); } finally { locked = false; }
    },
  },
};
const original = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
Object.defineProperty(globalThis, 'navigator', { value: navigator, configurable: true });
try {
  const crashed = await openOutput({ ...options, id });
  await crashed.write(block);
  assert.deepEqual(await recoverRecordings(), []);
  short = true;
  await assert.rejects(crashed.write(block), /storage/);
  await crashed.abort();
  const [recovered] = await recoverRecordings();
  assert.deepEqual(await contents(recovered.mp3), Buffer.concat([block, block.slice(0, 288)]));

  audio = new Blob();
  short = false;
  const broken = fileHandle();
  broken.createWritable = async () => ({
    async write() { throw new Error('Disk full'); }, async abort() {},
  });
  const fallback = await openOutput({ ...options, id, destination: broken });
  await fallback.write(block);
  assert.equal(fallback.status.direct, false);
  assert.match(fallback.status.warning, /failed/);
  await fallback.write(block, true);
  assert.deepEqual(await contents((await fallback.finish(prefix)).mp3), expected);
  await fallback.abort(); // Simulate worker teardown.
  assert.deepEqual(await contents((await recoverRecordings())[0].mp3), expected);
  await discardRecording(id);
  assert.deepEqual(await recoverRecordings(), []);
} finally {
  if (original) Object.defineProperty(globalThis, 'navigator', original);
  else delete globalThis.navigator;
}
console.log('Verified direct save, cancellation, recovery, short writes, locking and storage failures.');
