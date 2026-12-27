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

const tagFields = ['title', 'artist', 'album', 'track', 'year', 'genre'];
const podcastFields = ['feedUrl', 'episodeId', 'description', 'category', 'keywords'];
const metadataKeys = new Set([...tagFields, ...podcastFields, 'podcast', 'cover', 'chapters']);

function checkCoverSize(size) {
  if (!size || size > 16 * 1024 * 1024) throw new RangeError('Expected a nonempty cover up to 16 MiB');
}

// Only asynchronous entry points can read File and Blob contents. The
// standalone synchronous PCM encoder accepts the corresponding bytes.
export async function readMetadata(metadata, signal) {
  if (!(metadata?.cover instanceof Blob)) return metadata;
  const { cover } = metadata;
  checkCoverSize(cover.size);
  signal?.throwIfAborted();
  const bytes = await cover.arrayBuffer();
  signal?.throwIfAborted();
  return { ...metadata, cover: bytes };
}

function id3({ api, result, capacity }, metadata, rate, samples) {
  if (metadata === undefined) return null;
  if (!metadata || typeof metadata !== 'object' || Array.isArray(metadata)) {
    throw new TypeError('Expected a metadata object');
  }
  if (!api.granule_tag_input || !api.granule_id3) {
    throw new Error('Metadata requires a matching Granule WASM module');
  }
  for (const key of Object.keys(metadata)) {
    if (!metadataKeys.has(key)) throw new TypeError('Unknown metadata field: ' + key);
  }
  const { podcast = false, chapters = [], cover } = metadata;
  if (typeof podcast !== 'boolean') throw new TypeError('Expected a boolean podcast option');
  if (!Array.isArray(chapters) || chapters.length > 255) {
    throw new RangeError('Expected an array of up to 255 chapters');
  }
  if (chapters.length && !samples) throw new RangeError('Chapters require samplesPerChannel');

  const fields = [];
  let units = 0;
  function text(value) {
    if (typeof value !== 'string' || /[\0\uD800-\uDFFF]/u.test(value)) {
      throw new TypeError('Expected valid Unicode metadata text without null characters');
    }
    units += value.length;
    if (units > capacity) throw new RangeError('Metadata text exceeds 1 MiB');
    fields.push(value);
  }
  const isPodcast = podcast || podcastFields.some(key => metadata[key] !== undefined);
  for (const key of isPodcast ? [...tagFields, ...podcastFields] : tagFields) {
    text(metadata[key] === undefined ? '' : metadata[key]);
  }
  for (const { startMs, title } of chapters) {
    if (!Number.isInteger(startMs) || startMs < 0 || startMs > 0xffffffff) {
      throw new RangeError('Expected a nonnegative integer chapter startMs');
    }
    text(String(startMs));
    text(title);
  }
  const bytes = new TextEncoder().encode(fields.join('\0'));
  if (bytes.length > capacity) throw new RangeError('Metadata text exceeds 1 MiB');
  let image;
  if (cover !== undefined) {
    if (cover instanceof ArrayBuffer) image = new Uint8Array(cover);
    else if (ArrayBuffer.isView(cover) && Object.prototype.toString.call(cover) === '[object Uint8Array]') {
      image = cover;
    } else {
      throw new TypeError('Expected JPEG or PNG cover bytes');
    }
    checkCoverSize(image.byteLength);
  }
  const size = bytes.length + (image?.byteLength ?? 0);
  const ptr = api.granule_tag_input(size);
  if (!ptr) throw new Error('Cannot allocate metadata buffer');
  const dest = new Uint8Array(api.memory.buffer, ptr, size);
  dest.set(bytes);
  if (image) dest.set(image, bytes.length);
  return result(api.granule_id3(bytes.length, isPodcast, rate, BigInt(samples ?? 0))).slice();
}

export async function openWav(module, file) {
  const blob = file instanceof Blob;
  if (!blob && (typeof file?.stat !== 'function' || typeof file.read !== 'function')) {
    throw new TypeError('Expected a WAV File, Blob or file handle');
  }
  const fileSize = blob ? file.size : (await file.stat()).size;
  if (!Number.isSafeInteger(fileSize) || fileSize < 0) throw new RangeError('Invalid WAV file size');
  const state = instantiate(module);
  const { api, capacity, input, text, result } = state;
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
  async function* encodeChunks({ kbps = 96, gapless = true, metadata, onProgress, signal } = {}) {
    if (!Number.isInteger(kbps) || kbps < 1 || kbps > 320) throw new Error('Invalid bitrate');
    if (busy) throw new Error('Encoding already in progress');
    busy = true;
    try {
      signal?.throwIfAborted();
      const tag = metadata === undefined ? null
        : id3(state, await readMetadata(metadata, signal), rate, bytes / stride);
      signal?.throwIfAborted();
      const header = result(api.granule_start(kbps, Boolean(gapless)));
      if (tag?.length) yield tag;
      signal?.throwIfAborted();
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
  sampleRate, channels, kbps = 96, gapless = false, samplesPerChannel, metadata, signal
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
  let headers = [];
  const tag = id3(state, metadata, sampleRate, samplesPerChannel);
  if (tag?.length) headers.push(tag);
  const info = state.result(state.api.granule_start_pcm(
    sampleRate, channels, kbps, BigInt(samplesPerChannel ?? 0), gapless
  ));
  if (info.length) headers.push(info.slice());
  let remaining = samplesPerChannel;
  function cancel() {
    state = null;
    headers = null;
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
    const parts = headers ?? [];
    headers = null;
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

// Build a prefix from the exact recording length without replaying PCM.
export function recordingInfo(module, { sampleRate, channels, kbps, gapless = true, metadata }, samples) {
  const state = instantiate(module);
  const tag = id3(state, metadata, sampleRate, samples);
  if (!gapless) return tag ?? new Uint8Array();
  const info = state.result(state.api.granule_info_frame(sampleRate, channels, kbps, BigInt(samples)));
  return tag?.length ? joinChunks([tag, info]) : info.slice();
}
