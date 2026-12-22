// SPDX-License-Identifier: LGPL-2.0-or-later
import { createApi } from './api.mjs';

export const { openWav, encodeWav, createEncoder } = createApi(async () => {
  const response = await fetch(new URL('./granule.wasm', import.meta.url));
  if (!response.ok) throw new Error('Cannot load granule.wasm (HTTP ' + response.status + ')');
  return WebAssembly.compile(await response.arrayBuffer());
});
