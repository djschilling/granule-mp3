# granule-mp3

Encode streaming PCM and WAV files to MP3 in a browser or Node.js 22+ with WebAssembly. This ESM package includes TypeScript declarations and has no runtime dependencies. Granule is an independent Rust port of [Marco Arment's FLAME](https://github.com/marcoarment/flame), based on [LAME](https://lame.sourceforge.io/), built with extensive AI assistance.

Install with `npm install granule-mp3`. To upgrade from 0.4, run `npm install granule-mp3@^0.5.1`. Use `import` in an ES module.

## Live PCM input

Use `createEncoder` for one recording of any duration. The input can arrive in blocks of different sizes. Write each result before requesting the next block to keep memory bounded.

```js
import { createEncoder } from 'granule-mp3';

export async function encodeLive(blocks, write, signal) {
  const encoder = await createEncoder({ sampleRate: 48000, channels: 2, kbps: 96, signal });
  try {
    for await (const pcm of blocks) {
      const bytes = encoder.push(pcm);
      if (bytes.length) await write(bytes);
    }
    await write(encoder.finish());
  } finally {
    encoder.cancel();
  }
}
```

- Supply the original integer `sampleRate` (at least 44100 Hz) and `channels` (1 or 2). The default bitrate is 96 kbit/s. Higher sample rates are downsampled automatically.
- Use signed `Int16Array` or normalized `Float32Array` values. Stereo arrays must contain complete interleaved left/right pairs. Float values outside −1 to 1 are clipped. Web Audio `AudioBuffer` input must match the configured rate and channel count.
- After asynchronous initialization, `push` and `finish` are synchronous. Run them in a worker for sustained recording. Each result is an independent `Uint8Array`. The first results may be empty because the encoder needs 48 future frames plus analysis and reservoir buffering.
- Always append the result of `finish()`, even for a short clip. It closes the encoder. Use `cancel()` to discard pending audio. An aborted signal is checked between calls. Discard partial output after cancellation or an encoding failure.
- PCM streams default to audio frames only. For a known length, pass a positive integer `samplesPerChannel` before resampling. The encoder checks that the supplied length matches. Set `gapless: true` with that count to include the same Info frame as a gapless WAV encode.
- Pass a compiled module as the second argument to `createEncoder(options, module)` to use your own copy of this package’s WASM file.

## WAV input in the browser

Use a module worker for long recordings. The default loader fetches the bundled `granule.wasm` next to the browser entry point. Serve it with your application. No audio leaves the device.

```js
import { encodeWav } from 'granule-mp3';

const file = document.querySelector('input[type=file]').files[0];
const mp3 = await encodeWav(file, { kbps: 96, gapless: true });
```

If your bundler handles WASM separately, copy the exported `granule-mp3/granule.wasm` asset and call `openWav(file, module)` with a compiled `WebAssembly.Module`. The built-in loaders cache compilation and create an independent instance per recording.

## Podcast metadata

Use the same optional `metadata` object with `encodeWav`, `recording.encode`, `recording.encodeChunks` or `createEncoder`. This feature is in the development build after 0.5.1.

```js
import { readFile } from 'node:fs/promises';
import { encodeWav } from 'granule-mp3';

const metadata = {
  title: 'Episode 42', artist: 'Alex', album: 'Field Notes',
  feedUrl: 'https://example.org/feed.xml', episodeId: 'ep-42',
  description: 'A conversation about recording outside.',
  cover: await readFile('cover.jpg'),
  chapters: [{ startMs: 0, title: 'Intro' }, { startMs: 12500, title: 'Interview' }]
};
const wav = new Blob([await readFile('episode.wav')]);
const mp3 = await encodeWav(wav, { kbps: 96, metadata });
```

- Text fields are `title`, `artist`, `album`, `track`, `year` (four digits) and `genre`. Use strings. Text and chapter markers together can occupy up to 1 MiB in UTF-8, including field separators.
- Use `podcast: true` to mark an episode. Any of `feedUrl` (ASCII HTTP or HTTPS URL), `episodeId`, `description`, `category` or `keywords` also sets the marker.
- `cover` accepts a JPEG or PNG up to 16 MiB as a File, Blob, Uint8Array, Node.js Buffer or ArrayBuffer. Supply the actual image data. Granule checks the container signature and end marker and embeds the original bytes locally.
- Supply up to 255 chapters with increasing nonnegative integer starts in milliseconds. Each ends at the next start. The last ends at the recording duration rounded up to a millisecond. For PCM with chapters, set `samplesPerChannel` to the exact input length per channel before resampling. Unknown-length PCM can still include text and artwork.
- ID3v2.4 comes first, followed by the optional gapless Info frame and unchanged MP3 audio. Write all chunks in order, even during lookahead. Omit `metadata` for the previous output.

## Stream MP3 output in Node.js

```js
import { createWriteStream } from 'node:fs';
import { open } from 'node:fs/promises';
import { pipeline } from 'node:stream/promises';
import { openWav } from 'granule-mp3';

const file = await open('episode.wav', 'r');
try {
  const wav = await openWav(file);
  console.log(wav.info, wav.duration);
  await pipeline(wav.encodeChunks({ kbps: 80 }), createWriteStream('episode.mp3', { flags: 'wx' }));
} finally {
  await file.close();
}
```

`openWav` accepts a RIFF or RF64 WAV File or Blob. The WAV header must fit in the first MiB. Use mono or stereo at 44.1 kHz or above with signed 16-bit or 24-bit PCM or 32-bit float. Higher rates are downsampled to 44.1 or 48 kHz. See the [audio formats](https://github.com/djschilling/granule-mp3/blob/main/docs/usage.md#command-line).

For large files in Node.js pass a `FileHandle` as shown above. Some versions of `openAsBlob` report the wrong size above 4 GiB. Keep the handle open and the file unchanged until encoding finishes. Granule reads by position and leaves the handle open. Use `encodeChunks` for streaming output. Set `gapless: false` for MP3s of 4 GiB or more because the optional Info frame stores a 32-bit byte count.

- `wav.encode(options)` and `encodeWav(file, options)` return a Promise for an audio/mpeg Blob.
- `wav.encodeChunks(options)` yields independent Uint8Array blocks on demand. The input must be seekable. Discard partial output on errors or cancellation.
- `kbps` defaults to 96. Choose 32, 40, 48, 56, 64, 80, 96, 112, 128 or 160. Stereo also accepts 192, 224, 256 and 320.
- `gapless` defaults to true. Set it to false and omit `metadata` for audio frames only. Pass `onProgress(fraction)` or an AbortSignal as `signal` to monitor or cancel between blocks.
- Finish or close each iterator before reusing its recording. Use separate recordings to encode concurrently.

## Source and license

LGPL-2.0-or-later. See COPYING.txt, LICENSING.md and NOTICE.md in the package. Extract source.tar.gz and run `./scripts/build-npm.sh` with Rust (including wasm32-unknown-unknown), Node.js and npm to rebuild. Keep the WASM replaceable and include corresponding source and notices when redistributing.
