// SPDX-License-Identifier: LGPL-2.0-or-later
import { openWav as open, createEncoder as create } from './encoder.mjs';

// Cache compilation, never the mutable instance. A failed fetch can be retried.
export function createApi(load) {
  let compiled;
  function loadModule() {
    compiled ??= load().catch(error => {
      compiled = undefined;
      throw error;
    });
    return compiled;
  }
  async function createEncoder(options, module) {
    options?.signal?.throwIfAborted();
    return create(module ?? await loadModule(), options);
  }
  async function openWav(file, module) {
    return open(module ?? await loadModule(), file);
  }
  async function encodeWav(file, options) {
    options?.signal?.throwIfAborted();
    return (await openWav(file)).encode(options);
  }
  return { openWav, encodeWav, createEncoder };
}
