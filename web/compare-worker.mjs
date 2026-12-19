// SPDX-License-Identifier: LGPL-2.0-or-later
import { openWav } from './encoder.mjs';

self.onmessage = async ({ data: { clip, rates } }) => {
  try {
    const response = await fetch('./granule.wasm');
    if (!response.ok) throw new Error('Cannot load the Granule encoder.');
    const wav = await openWav(await WebAssembly.compile(await response.arrayBuffer()), clip);
    const files = [];
    for (const kbps of rates) {
      files.push(await wav.encode({
        kbps,
        onProgress: part => self.postMessage({ kbps, fraction: (files.length + part) / rates.length }),
      }));
    }
    self.postMessage({ files });
  } catch (error) {
    self.postMessage({ error: error.message });
  }
};
