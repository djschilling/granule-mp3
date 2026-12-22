// SPDX-License-Identifier: LGPL-2.0-or-later
// Each recording owns its encoder state and WebAssembly memory.
function instantiate(module) {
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

  return { api, capacity, input, text, result };
}

export async function openWav(module, file) {
  const blob = file instanceof Blob;
  if (!blob && (typeof file?.stat !== 'function' || typeof file.read !== 'function')) {
    throw new TypeError('Expected a WAV File, Blob or file handle');
  }
  const fileSize = blob ? file.size : (await file.stat()).size;
  if (!Number.isSafeInteger(fileSize) || fileSize < 0) throw new RangeError('Invalid WAV file size');
  const { api, capacity, input, text, result } = instantiate(module);
  // Use positional reads for large Node files. Some openAsBlob versions
  // truncate the file size to 32 bits. The caller retains the file handle.
  const buffer = blob ? null : new Uint8Array(Math.min(fileSize, capacity));

  async function load(offset, length) {
    let data;
    if (blob) {
      data = new Uint8Array(await file.slice(offset, offset + length).arrayBuffer());
      if (data.length !== length) throw new Error('Truncated WAV data');
    } else {
      let n = 0;
      while (n < length) {
        const { bytesRead } = await file.read(buffer, n, length - n, offset + n);
        if (!Number.isInteger(bytesRead) || bytesRead <= 0 || bytesRead > length - n) {
          throw new Error('Truncated WAV data');
        }
        n += bytesRead;
      }
      data = buffer.subarray(0, length);
    }
    new Uint8Array(api.memory.buffer, input, length).set(data);
  }

  const size = Math.min(fileSize, capacity);
  await load(0, size);
  const info = Object.freeze(JSON.parse(text.decode(result(api.granule_probe(size)))));
  const { offset, bytes, stride, rate } = info;
  if (!Number.isSafeInteger(offset + bytes)) throw new Error('WAV exceeds the safe file offset range');
  if (offset + bytes > fileSize) throw new Error('Truncated WAV data');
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

const littleEndian = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;

// Accept typed arrays from other realms and AudioBuffers in worker-friendly
// environments without requiring a global AudioBuffer constructor.
function pcmBlock(input, sampleRate, channels) {
  const planar = typeof input?.getChannelData === 'function';
  let planes;
  if (planar) {
    if (input.sampleRate !== sampleRate || input.numberOfChannels !== channels) {
      throw new RangeError('AudioBuffer rate or channel count does not match the encoder');
    }
    planes = Array.from({ length: channels }, (_, i) => input.getChannelData(i));
  } else {
    planes = [input];
  }
  const kind = value => ArrayBuffer.isView(value) && Object.prototype.toString.call(value);
  const width = !planar && kind(input) === '[object Int16Array]' ? 2 : 4;
  for (const plane of planes) {
    if (width === 4) {
      if (kind(plane) !== '[object Float32Array]') {
        throw new TypeError('Expected Int16Array, Float32Array or AudioBuffer');
      }
      // Reject the entire call before submitting any part of a large block.
      for (let i = 0; i < plane.length; i++) {
        if (!Number.isFinite(plane[i])) throw new RangeError('Expected finite PCM samples');
      }
    }
    if (planar && plane.length !== input.length) throw new RangeError('Invalid AudioBuffer channel length');
  }
  const frames = input.length * planes.length / channels;
  if (!Number.isInteger(frames)) throw new RangeError('Incomplete stereo pair');
  return { planes, width, frames };
}

function copyPcm({ api, input }, { planes, width }, start, count, channels) {
  const values = count * channels;
  if (planes.length === 1 && littleEndian) {
    const src = planes[0];
    const bytes = new Uint8Array(src.buffer, src.byteOffset + start * channels * width, values * width);
    new Uint8Array(api.memory.buffer, input, bytes.length).set(bytes);
    return;
  }
  // Web Audio stores one array per channel. Interleave directly into the
  // advertised input region so temporary space stays independent of duration.
  const dest = new DataView(api.memory.buffer, input, values * width);
  for (let i = 0; i < values; i++) {
    const j = start * channels + i;
    const value = planes[j % planes.length][Math.floor(j / planes.length)];
    if (width === 2) dest.setInt16(i * width, value, true);
    else dest.setFloat32(i * width, value, true);
  }
}

function joinChunks(parts) {
  if (parts.length === 1) return parts[0];
  const bytes = new Uint8Array(parts.reduce((sum, chunk) => sum + chunk.length, 0));
  let offset = 0;
  for (const part of parts) {
    bytes.set(part, offset);
    offset += part.length;
  }
  return bytes;
}

export function createEncoder(module, {
  sampleRate, channels, kbps = 96, gapless = false, samplesPerChannel, signal
} = {}) {
  signal?.throwIfAborted();
  if (!Number.isInteger(sampleRate) || sampleRate < 44100 || sampleRate > 0xffffffff) {
    throw new RangeError('Expected an integer sampleRate of at least 44100 Hz');
  }
  if (channels !== 1 && channels !== 2) throw new RangeError('Expected one or two channels');
  if (!Number.isInteger(kbps) || kbps < 1 || kbps > 320) throw new RangeError('Invalid bitrate');
  if (typeof gapless !== 'boolean') throw new TypeError('Expected a boolean gapless option');
  if ((samplesPerChannel !== undefined || gapless) &&
      (!Number.isSafeInteger(samplesPerChannel) || samplesPerChannel < 1)) {
    throw new RangeError('Expected a positive samplesPerChannel count for a known length');
  }

  let state = instantiate(module);
  if (!state.api.granule_start_pcm || !state.api.granule_push_pcm) {
    throw new Error('PCM streaming requires a matching Granule WASM module');
  }
  let header = state.result(state.api.granule_start_pcm(
    sampleRate, channels, kbps, BigInt(samplesPerChannel ?? 0), gapless
  )).slice();
  let remaining = samplesPerChannel;
  function cancel() {
    state = null;
    header = null;
  }
  function check() {
    if (signal?.aborted) {
      cancel();
      signal.throwIfAborted();
    }
    if (!state) throw new Error('PCM encoder is closed');
  }

  function push(input) {
    check();
    const block = pcmBlock(input, sampleRate, channels);
    if (remaining !== undefined && block.frames > remaining) throw new RangeError('Too many PCM samples');
    if (!block.frames) return new Uint8Array(0);
    const stride = block.width * channels;
    const limit = Math.min(16384, Math.floor(state.capacity / stride));
    const parts = header?.length ? [header] : [];
    header = null;
    try {
      for (let start = 0; start < block.frames; start += limit) {
        const count = Math.min(limit, block.frames - start);
        copyPcm(state, block, start, count, channels);
        const chunk = state.result(state.api.granule_push_pcm(count * stride, block.width));
        if (chunk.length) parts.push(chunk.slice());
      }
      if (remaining !== undefined) remaining -= block.frames;
      return joinChunks(parts);
    } catch (error) {
      cancel();
      throw error;
    }
  }

  function finish() {
    check();
    try {
      return state.result(state.api.granule_finish()).slice();
    } finally {
      cancel();
    }
  }

  return { push, finish, cancel };
}

// Live recordings keep compressed chunks for download. Build the prefix
// only after the exact duration is known, without replaying the PCM.
export function recordingInfo(module, { sampleRate, channels, kbps }, samples) {
  const { api, result } = instantiate(module);
  return result(api.granule_info_frame(sampleRate, channels, kbps, BigInt(samples))).slice();
}
