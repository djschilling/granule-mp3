// SPDX-License-Identifier: LGPL-2.0-or-later
import { readFile } from 'node:fs/promises';
import { createApi } from './api.mjs';

export const { openWav, encodeWav, createEncoder } = createApi(async () =>
  WebAssembly.compile(await readFile(new URL('./granule.wasm', import.meta.url))));
