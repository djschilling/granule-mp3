# Granule in the browser

[Open the browser demo](https://djschilling.github.io/granule-mp3/). Drop a WAV file onto the page or choose **Try a sample** to generate a short stereo loop locally. Select a constant bitrate and choose **Encode MP3**. The result shows the size change, elapsed encoding time and speed relative to playback. Use **Original** and **MP3** to switch at the current position. Choose **Download MP3** to save the result before changing settings or replacing the input.

The live demo tracks tested builds of `main` and may include features beyond the latest CLI and library release.

## Record from the microphone

Use the [local build](#run-locally) or an HTTPS deployment in a browser with Web Audio, AudioWorklet, module workers and WebAssembly.

1. Select **Microphone**. Choose a mono bitrate from 32 to 160 kbit/s and leave **Gapless** on for precise trimming in compatible players.
2. For long sessions, enable **Keep a recovery copy in this browser**. If **Save directly to file…** is available, choose a new, empty MP3 file. Granule checks for an existing recording before opening the writer.
3. Select **Start recording** and allow microphone access. Check the timer, input level and storage status. The speakers stay silent. **Add chapter** marks the current position with a numbered title, up to 255 chapters. Direct saving needs the recovery copy to insert chapters.
4. Select **Stop & export** and wait for confirmation. The browser commits the selected file on close. Otherwise use **Download MP3**. **Cancel** discards the recording and its backup, even while permission is pending. The file picker may leave an empty file behind.

### Local storage and recovery

Granule sends no audio to a server. A worker encodes 48 kHz mono PCM, writes complete MP3 frames about once a second and keeps a small waveform overview. The [capture worklet](https://github.com/djschilling/granule-mp3/blob/main/web/capture-worklet.mjs) transfers blocks of 2,048 samples and a final partial block on stop. At 96 kbit/s, one hour takes about 43 MB per copy. Allow space for both the destination and the backup when using both.

The [recovery copy](https://github.com/djschilling/granule-mp3/blob/main/web/recording-store.mjs) uses the browser's origin-private file system and Web Locks. It contains MP3 data only. It is enabled by default where supported. Turn it off before recording on a shared device. With neither a file nor browser storage, the demo keeps the compressed MP3 in memory until you download or leave the page. Check for **No crash recovery** or **Recovery unavailable** before relying on a long session.

- Keep the tab open and the screen awake. If the microphone disconnects, Web Audio pauses or the capture queue fills, Granule tries to finish the captured part and marks it **Recording interrupted**.
- After a crash or reload, reopen the same site in the same browser profile. Under **Local recordings**, choose **Download MP3**. An abrupt stop can lose the last few seconds, including the encoder lookahead, and any unfinalized chapters and gapless trim. Very short sessions may have no complete frames yet. Recovery exports the saved part. Start a new recording to continue.
- Direct saving removes the backup after success. In download mode, close the preview with **×** to see the local copy. Select **Delete** and confirm to erase it. Anyone with access to that browser profile may be able to download it. Clearing site data, private browsing and browser storage limits can remove copies. Keep a separate download for important recordings.

Only WAV inputs support original playback, bitrate comparisons and blind tests.

## Compare bitrates and take a blind test

Move the playback slider to a passage you want to hear, then select **Compare bitrates**. The demo encodes a loop of up to 20 seconds at 64, 80, 96 and 128 kbit/s. If you selected another bitrate in the main panel, it joins the comparison. Each button shows the size of that excerpt. Click a version to play it, then switch versions without losing your place. Close the dialog to return to the full recording. Comparisons always use gapless MP3s and leave the export settings and any existing download alone.

If the browser pauses audio, tap **Play** or a version button to resume. The comparison can prepare while playback is blocked.

1. Choose two different versions as **A** and **B**. Try the original against 64 kbit/s, or compare 64 and 96 kbit/s directly.
2. Select **Start test**. For each round, **X** is independently assigned to A or B with equal probability. Listen to all three in any order. Replay and seek as often as you like.
3. Choose **X is A** or **X is B**. After ten answers, the demo shows the number correct. Guessing averages five correct answers. The test measures whether you can tell these versions apart in this excerpt. It cannot establish which one you prefer.

Web Audio decodes each clip at the same playback rate. When decoding leaves extra samples, Granule estimates delay by comparing the signals and uses their common duration. Playback matches root mean square (RMS) levels by attenuation and crossfades over 8 ms. This affects listening only. All references share a playback clock. Browser decoders and audio hardware can differ, so treat this as an informal listening test.

Clips are capped at 16 MiB of source PCM and must last at least 0.25 seconds. Near the end of a recording, the start moves back to allow up to one second of audio. The comparison needs an audible passage and browser support for decoding both formats. Close the dialog to cancel or discard a test. Scores and audio stay in the tab.

## Run locally

From a repository checkout with Rust 1.91 or later, a POSIX shell and Python 3, run the following commands.

```sh
rustup target add wasm32-unknown-unknown
./scripts/build-web.sh
python3 -m http.server 8173 --bind 127.0.0.1 --directory target/web
```

Open [localhost](http://127.0.0.1:8173/) in a modern browser. Alternatively, extract the `granule-web` artifact from a successful [CI run](https://github.com/djschilling/granule-mp3/actions/workflows/ci.yml) and run the server from the extracted directory without `--directory target/web`. Directly opening the HTML file does not start the module worker.

The directory contains static files, the Rust WebAssembly module, license, attribution and matching source. Serve it over HTTP or HTTPS with a JavaScript MIME type for `.mjs`. Relative URLs work under a subdirectory. There is no upload endpoint, telemetry, remote font or runtime CDN. The sample is synthesized in the browser. Closing the tab releases the microphone. Local recovery copies can persist.

## Supported audio and limits

- The demo reads the [same WAV layouts](usage.md#command-line) as the CLI, including RF64. Use mono or stereo at 44,100 Hz or above. The first audio chunk header must be within the first MiB. Original playback depends on browser support for the source format. The comparison tool converts short RF64 excerpts to RIFF in memory.
- Mono supports 32–160 kbit/s and stereo supports 32–320 kbit/s at the listed MPEG rates. Higher input rates are downsampled by Granule. Gapless metadata is on by default in the demo. Turn it off for a tag-free stream. The demo controls do not edit ID3 tags. The JavaScript API can add them during export.
- One worker runs one serial Rust encoder. It reads at most 16,384 sample times per block. For WAV conversion and in-memory microphone downloads, memory use grows with MP3 size. Use file-backed capture for long microphone sessions and the CLI for large WAV files. Gapless headers support MP3 sizes below 4 GiB.
- The waveform samples peaks in the first input channel. Playback switches use the browser's media controls internally and can have a short seek delay. Use **Compare bitrates** for synchronized switching.

## Use the npm package

Run `npm install granule-mp3` in your project. The [package](https://www.npmjs.com/package/granule-mp3) includes ESM entry points for Node.js 22+ and browsers, TypeScript declarations, the WASM binary, license notices and source. There are no runtime dependencies.

In a browser, serve `granule.wasm` next to the browser entry point. If your bundler emits WASM separately, load the exported `granule-mp3/granule.wasm` asset and pass a compiled WebAssembly module as the second argument to `openWav`.

```js
import { openWav } from 'granule-mp3';

export async function encodeTo(file, writable, signal) {
  const wav = await openWav(file);
  for await (const chunk of wav.encodeChunks({ kbps: 96, signal })) {
    await writable.write(chunk);
  }
}
```

Pass a File or Blob and a writer that accepts Uint8Array blocks. The caller owns the writer and closes it on success or discards partial data on error. Use `encodeWav(file, options)` for a complete Blob. For RF64 files over 4 GiB in Node.js, the package accepts an open `FileHandle` for positional reads. See the [package guide](https://github.com/djschilling/granule-mp3/blob/v0.5.1/npm/README.md) for a Node.js file pipeline and options for bundlers.

## Streaming PCM

`createEncoder` accepts audio as it arrives, without a WAV header or a known duration. This requires `granule-mp3` 0.5.0 or later. Keep one encoder per recording.

```js
import { createEncoder } from 'granule-mp3';

export async function streamAudio(blocks, writable, signal) {
  const encoder = await createEncoder({ sampleRate: 48000, channels: 2, kbps: 96, signal });
  try {
    for await (const block of blocks) {
      const bytes = encoder.push(block);
      if (bytes.length) await writable.write(bytes);
    }
    await writable.write(encoder.finish());
  } finally {
    encoder.cancel();
  }
}
```

Pass a sequence of interleaved `Int16Array` or `Float32Array` blocks, or Web Audio `AudioBuffer` objects. For stereo, each block must contain complete left/right pairs. Use the original sample rate and channel count for the entire recording. Invalid blocks are rejected before any of their samples are processed.

`push()` and `finish()` return independent byte arrays synchronously. For continuous capture, send PCM to a worker and keep encoding off the audio rendering thread. The 48-frame lookahead alone spans about 1.15 seconds at 48 kHz. A short recording can produce its entire MP3 in `finish()`. Always write that final block. The caller closes the destination on success and discards partial output on failure or cancellation.

By default the stream contains only audio frames, equivalent to `encodeWav(file, { gapless: false })` for the same samples, bitrate and WASM build. To request gapless metadata when the duration is known, pass `gapless: true` and the exact `samplesPerChannel` before resampling. The length is checked even if gapless metadata is disabled.

## Podcast metadata

The development build after 0.5.1 accepts `metadata` for WAV input and PCM streaming. Use the [local npm build](#build-the-npm-package) with its matching WASM binary.

```js
import { encodeWav } from 'granule-mp3';

export function episode(wavFile, coverFile) {
  return encodeWav(wavFile, {
    metadata: {
      title: 'Episode 42', artist: 'Alex', podcast: true, cover: coverFile,
      chapters: [{ startMs: 0, title: 'Opening' }, { startMs: 12500, title: 'Interview' }]
    }
  });
}
```

Provide a local JPEG or PNG (up to 16 MiB). The npm API accepts File, Blob, ArrayBuffer and Uint8Array, including Node.js Buffer. For the standalone synchronous `createEncoder(module, options)`, read a File or Blob with `await coverFile.arrayBuffer()` first.

Use integer milliseconds for up to 255 ordered chapter starts. Each start must fall within the recording. The encoder uses the input sample count for the last end time. Supply `samplesPerChannel` for PCM with chapters. Streams of unknown duration can include text and artwork. The microphone worker uses the final sample count to write the chapter and gapless headers. It can reuse the saved MP3 frames without re-encoding.

ID3 is independent of `gapless`. A WAV chunk iterator can emit the tag before the Info frame. A PCM stream returns the tag on its first nonempty input block, even before audio frames are ready. Keep all output bytes in order. See the [complete field list](https://github.com/djschilling/granule-mp3/blob/main/npm/README.md#podcast-metadata).

## Build the npm package

With the Rust target above, Node.js 22+ and npm installed, run the following in the repository.

```sh
./scripts/build-npm.sh
node scripts/check-npm.mjs
```

Install the generated tarball in a separate project with `npm install /path/to/target/npm/granule-mp3-0.5.1.tgz`.

## Use the standalone demo module

Serve `encoder.mjs` and `granule.wasm` together. The following code runs in an ES module beside those files. In a UI, call it in a worker as in [worker.mjs](https://github.com/djschilling/granule-mp3/blob/main/web/worker.mjs) to keep playback and controls responsive.

```js
import { openWav } from './encoder.mjs';

const response = await fetch(new URL('./granule.wasm', import.meta.url));
if (!response.ok) throw new Error('Cannot load encoder');
const module = await WebAssembly.compile(await response.arrayBuffer());

export async function toMp3(file) {
  const recording = await openWav(module, file);
  return recording.encode({ kbps: 96, gapless: true });
}
```

`openWav` accepts a File or Blob. It returns `info` (input and output rates, channel count, format, byte offset, data size and stride), `duration` in seconds and `encode`. The standalone module takes the compiled module first. The npm wrapper loads it automatically. Each encode returns an MP3 Blob. For streaming output, iterate over `recording.encodeChunks(options)`. An optional `onProgress` callback receives fractions from 0 to 1. Await completion before reusing a recording. Terminating the worker cancels encoding. Reuse the compiled module across files, with a fresh instance per recording.

For live input, import `createEncoder` from the same standalone module. Call `createEncoder(module, { sampleRate: 48000, channels: 2 })` synchronously with a compiled module. Its `push`, `finish` and `cancel` methods work like those in the npm example above.

## Verify the build

With Node.js 22 or later and FFmpeg on the path, run the following after building the demo.

```sh
cargo build --release --locked --offline --bin granule
node scripts/check-web.mjs
node scripts/check-listening.mjs
```

The recording tests cover short writes, cancellation, recovery, storage failures, active recordings in other tabs and byte identity with PCM encoding. The listening tests check all 1,024 possible ten-round sequences, timing offsets, level matching, excerpts and relative file sizes. The encoder check covers all 48 output profiles, high-rate 24-bit and float input, gapless trimming, invalid data and ID3 bytes against the native CLI. FFprobe verifies cover formats and chapter times. The checks compare tagged and untagged audio from the same WASM build. Native and WebAssembly builds can make slightly different floating-point decisions. Compare decoded signals as well as file sizes. The [native comparison protocol](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/flame-1a4f065/README.md) describes the speech and music corpus.

For the 0.3.0 development build, 16 of 21 speech and music cases matched the native MP3 bytes exactly. The mean ViSQOL audio scores were 4.2647 for WebAssembly and 4.2648 for native Rust. The largest absolute difference was 0.0012. These scores describe this corpus only. See the [per-case measurements](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/wasm/quality.csv).

Both builds used Rust 1.100.0 in release mode on an Apple M5 Pro, with Node.js 22.21.1 hosting the module. For comparison, wrap each verified PCM input from the native protocol in a 16-bit WAV header. Encode with the listed bitrate using `granule --serial` and `recording.encode({ kbps, gapless: false })`. Decode both with FFmpeg to float PCM and verify the 1,105-sample alignment before applying the same SNR and ViSQOL measurements as the native comparison.
