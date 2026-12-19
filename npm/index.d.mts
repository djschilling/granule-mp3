// SPDX-License-Identifier: LGPL-2.0-or-later
export interface EncodeOptions {
  /** Total CBR bitrate in kbit/s. Defaults to 96. */
  kbps?: number;
  /** Include a gapless Info frame. Defaults to true. */
  gapless?: boolean;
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

export function openWav(file: Blob, module?: WebAssembly.Module): Promise<Recording>;
export function encodeWav(file: Blob, options?: EncodeOptions): Promise<Blob>;
