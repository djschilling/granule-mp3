// SPDX-License-Identifier: LGPL-2.0-or-later
// No browser globals required. Pass a File or Blob and a compiled WebAssembly.Module.
export async function openWav(module, file) {
  if (!(file instanceof Blob)) throw new TypeError('Expected a WAV File or Blob');
  const { exports: api } = new WebAssembly.Instance(module);
  const capacity = api.granule_capacity();
  const input = api.granule_input();
  const text = new TextDecoder();
  function result(length) {
    // Rust allocations can grow memory and detach earlier typed arrays.
    const ptr = api.granule_output();
    const bytes = new Uint8Array(api.memory.buffer, ptr, Math.abs(length));
    if (length < 0) throw new Error(text.decode(bytes));
    return bytes;
  }

  async function load(offset, length) {
    const data = await file.slice(offset, offset + length).arrayBuffer();
    if (data.byteLength !== length) throw new Error('Truncated WAV data');
    new Uint8Array(api.memory.buffer, input, length).set(new Uint8Array(data));
  }

  const size = Math.min(file.size, capacity);
  await load(0, size);
  const info = Object.freeze(JSON.parse(text.decode(result(api.granule_probe(size)))));
  const { offset, bytes, stride, rate } = info;
  if (offset + bytes > file.size) throw new Error('Truncated WAV data');
  const duration = bytes / stride / rate;
  let busy = false;

  // Yield owned chunks. A consumer can pause between blocks without retaining
  // views into the instance's growable memory, or break early and start over.
  async function* encodeChunks({ kbps = 96, gapless = true, onProgress, signal } = {}) {
    if (!Number.isInteger(kbps) || kbps < 1 || kbps > 320) throw new Error('Invalid bitrate');
    if (busy) throw new Error('Encoding already in progress');
    busy = true;
    try {
      signal?.throwIfAborted();
      const header = result(api.granule_start(kbps, Boolean(gapless)));
      if (header.length) yield header.slice();
      const block = Math.min(Math.floor(capacity / stride), 16384) * stride;
      for (let i = 0; i < bytes; i += block) {
        signal?.throwIfAborted();
        const length = Math.min(block, bytes - i);
        await load(offset + i, length);
        signal?.throwIfAborted();
        const chunk = result(api.granule_push(length));
        if (chunk.length) yield chunk.slice();
        if (i + length < bytes) onProgress?.((i + length) / bytes);
      }
      signal?.throwIfAborted();
      const tail = result(api.granule_finish());
      if (tail.length) yield tail.slice();
      onProgress?.(1);
    } finally {
      busy = false;
    }
  }

  async function encode(options) {
    const parts = [];
    for await (const chunk of encodeChunks(options)) parts.push(chunk);
    return new Blob(parts, { type: 'audio/mpeg' });
  }

  return { info, duration, encode, encodeChunks };
}
