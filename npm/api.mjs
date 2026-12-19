// SPDX-License-Identifier: LGPL-2.0-or-later
import { openWav as open } from './encoder.mjs';

// Cache compilation, never the mutable instance. A failed fetch can be retried.
export function createApi(load) {
  let compiled;
  async function openWav(file, module) {
    if (module === undefined) {
      compiled ??= load().catch(error => {
        compiled = undefined;
        throw error;
      });
      module = await compiled;
    }
    return open(module, file);
  }
  async function encodeWav(file, options) {
    options?.signal?.throwIfAborted();
    return (await openWav(file)).encode(options);
  }
  return { openWav, encodeWav };
}
