# granule-mp3

Encode WAV files to MP3 in a browser or Node.js 22+ with WebAssembly. This ESM package includes TypeScript declarations and has no runtime dependencies. Granule is an independent Rust port of [Marco Arment's FLAME](https://github.com/marcoarment/flame), based on [LAME](https://lame.sourceforge.io/), built with extensive AI assistance.

Install with `npm install granule-mp3`. Use `import` in an ES module.

## Browser

Use a module worker for long recordings. The default loader fetches the bundled `granule.wasm` next to the browser entry point. Serve it with your application. No audio leaves the device.

```js
import { encodeWav } from 'granule-mp3';

const file = document.querySelector('input[type=file]').files[0];
const mp3 = await encodeWav(file, { kbps: 96, gapless: true });
```

If your bundler handles WASM separately, copy the exported `granule-mp3/granule.wasm` asset and call `openWav(file, module)` with a compiled `WebAssembly.Module`. The built-in loaders cache compilation and create an independent instance per recording.

## Stream MP3 output in Node.js

```js
import { openAsBlob, createWriteStream } from 'node:fs';
import { pipeline } from 'node:stream/promises';
import { openWav } from 'granule-mp3';

const wav = await openWav(await openAsBlob('episode.wav'));
console.log(wav.info, wav.duration);
await pipeline(wav.encodeChunks({ kbps: 80 }), createWriteStream('episode.mp3', { flags: 'wx' }));
```

`openWav` accepts a File or Blob. The WAV header must fit in the first MiB. Use mono or stereo at 44.1 kHz or above with signed 16-bit or 24-bit PCM or 32-bit float. Higher rates are downsampled to 44.1 or 48 kHz. See the [audio formats](https://github.com/djschilling/granule-mp3/blob/main/docs/usage.md#command-line).

- `wav.encode(options)` and `encodeWav(file, options)` return a Promise for an audio/mpeg Blob.
- `wav.encodeChunks(options)` yields independent Uint8Array blocks on demand. The input must be seekable. Discard partial output on errors or cancellation.
- `kbps` defaults to 96. Choose 32, 40, 48, 56, 64, 80, 96, 112, 128 or 160. Stereo also accepts 192, 224, 256 and 320.
- `gapless` defaults to true. Set it to false for audio frames only. Pass `onProgress(fraction)` or an AbortSignal as `signal` to monitor or cancel between blocks.
- Finish or close each iterator before reusing its recording. Use separate recordings to encode concurrently.

## Source and license

LGPL-2.0-or-later. See COPYING.txt, LICENSING.md and NOTICE.md in the package. Extract source.tar.gz and run `./scripts/build-npm.sh` with Rust (including wasm32-unknown-unknown), Node.js and npm to rebuild. Keep the WASM replaceable and include corresponding source and notices when redistributing.
