// SPDX-License-Identifier: LGPL-2.0-or-later
export interface Chapter {
  /** Inclusive start in whole milliseconds, relative to the original audio. */
  readonly startMs: number;
  readonly title: string;
}

/** Optional ID3v2.4 prefix. Podcast fields also set the podcast marker. */
export interface Metadata {
  title?: string;
  artist?: string;
  album?: string;
  track?: string;
  /** Four digits, for example "2026". */
  year?: string;
  genre?: string;
  podcast?: boolean;
  /** ASCII HTTP(S) feed URL. */
  feedUrl?: string;
  episodeId?: string;
  description?: string;
  category?: string;
  keywords?: string;
  /** JPEG or PNG bytes, up to 16 MiB. Includes File and Node.js Buffer. */
  cover?: Blob | ArrayBuffer | Uint8Array;
  /** Up to 255 increasing starts. Streaming PCM needs samplesPerChannel. */
  chapters?: readonly Chapter[];
}

export interface EncodeOptions {
  /** Total CBR bitrate in kbit/s. Defaults to 96. */
  kbps?: number;
  /** Include a gapless Info frame. Defaults to true. */
  gapless?: boolean;
  metadata?: Metadata;
  onProgress?: (fraction: number) => void;
  signal?: AbortSignal;
}

export interface WavInfo {
  readonly rate: number;
  readonly outputRate: 44100 | 48000;
  readonly channels: 1 | 2;
  readonly format: 's16' | 's24' | 's24in32' | 'f32';
  readonly stride: number;
  readonly offset: number;
  readonly bytes: number;
}

export interface Recording {
  readonly info: WavInfo;
  /** Recording length in seconds. */
  readonly duration: number;
  encode(options?: EncodeOptions): Promise<Blob>;
  /** Consume or close the iterator before starting another encode on this recording. */
  encodeChunks(options?: EncodeOptions): AsyncGenerator<Uint8Array<ArrayBuffer>, void, unknown>;
}

/** Positional reads from a caller-owned Node.js FileHandle. */
export interface WavFileHandle {
  stat(): Promise<{ size: number }>;
  read(buffer: Uint8Array, offset: number, length: number, position: number): Promise<{ bytesRead: number }>;
}

export function openWav(file: Blob | WavFileHandle, module?: WebAssembly.Module): Promise<Recording>;
export function encodeWav(file: Blob | WavFileHandle, options?: EncodeOptions): Promise<Blob>;

/** Web Audio AudioBuffer shape, also usable without browser globals. */
export interface PcmAudioBuffer {
  readonly sampleRate: number;
  readonly numberOfChannels: number;
  readonly length: number;
  getChannelData(channel: number): Float32Array;
}

export type PcmBlock = Int16Array | Float32Array | PcmAudioBuffer;

export interface PcmOptions {
  /** Input rate per channel in Hz. Must be an integer of at least 44100. */
  sampleRate: number;
  channels: 1 | 2;
  /** Total CBR bitrate in kbit/s. Defaults to 96. */
  kbps?: number;
  /** Exact input length per channel before resampling. Omit for live audio. */
  samplesPerChannel?: number;
  /** Include an Info frame. Defaults to false. Requires samplesPerChannel. */
  gapless?: boolean;
  metadata?: Metadata;
  signal?: AbortSignal;
}

export interface PcmEncoder {
  /** Submit interleaved samples or an AudioBuffer. The owned result may be empty. */
  push(input: PcmBlock): Uint8Array<ArrayBuffer>;
  /** Return all delayed frames and close the encoder. Call exactly once. */
  finish(): Uint8Array<ArrayBuffer>;
  /** Drop pending audio and close the encoder. Safe to repeat. */
  cancel(): void;
}

/** Start a recording without a WAV header or a known duration. */
export function createEncoder(options: PcmOptions, module?: WebAssembly.Module): Promise<PcmEncoder>;
