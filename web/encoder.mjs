// SPDX-License-Identifier: LGPL-2.0-or-later
// No browser globals required. Pass a File or Blob and a compiled WebAssembly.Module.
export async function openWav(module, file) {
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

  async function encode({ kbps = 96, gapless = true, onProgress = () => {} } = {}) {
    if (!Number.isInteger(kbps) || kbps < 1 || kbps > 320) throw new Error('Invalid bitrate');
    if (busy) throw new Error('Encoding already in progress');
    busy = true;
    try {
      const parts = [];
      const save = length => {
        const data = result(length);
        if (length) parts.push(data.slice());
      };
      save(api.granule_start(kbps, Boolean(gapless)));
      const block = Math.min(Math.floor(capacity / stride), 16384) * stride;
      for (let i = 0; i < bytes; i += block) {
        const length = Math.min(block, bytes - i);
        await load(offset + i, length);
        save(api.granule_push(length));
        if (i + length < bytes) onProgress((i + length) / bytes);
      }
      save(api.granule_finish());
      onProgress(1);
      return new Blob(parts, { type: 'audio/mpeg' });
    } finally {
      busy = false;
    }
  }

  return { info, duration, encode };
}
