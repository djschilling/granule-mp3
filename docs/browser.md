# Granule in the browser

[Open the browser demo](https://djschilling.github.io/granule-mp3/). Drop a WAV file onto the page or choose **Try a sample** to generate a short stereo loop locally. Select a constant bitrate and choose **Encode MP3**. The result shows the size change, elapsed encoding time and speed relative to playback. Use **Original** and **MP3** to switch at the current position. Choose **Download MP3** to save the result before changing settings or replacing the input.

The live demo tracks tested builds of `main` and may include features beyond the latest CLI and library release.

## Run locally

From a repository checkout with Rust 1.91 or later, a POSIX shell and Python 3, run the following commands.

```sh
rustup target add wasm32-unknown-unknown
./scripts/build-web.sh
python3 -m http.server 8173 --bind 127.0.0.1 --directory target/web
```

Open [localhost](http://127.0.0.1:8173/) in a modern browser. Alternatively, extract the `granule-web` artifact from a successful [CI run](https://github.com/djschilling/granule-mp3/actions/workflows/ci.yml) and run the server from the extracted directory without `--directory target/web`. Directly opening the HTML file does not start the module worker.

The directory contains static files, the Rust WebAssembly module, license, attribution and matching source. Serve it over HTTP or HTTPS with a JavaScript MIME type for `.mjs`. Relative URLs work under a subdirectory. There is no upload endpoint, telemetry, remote font or runtime CDN. The sample is synthesized in the browser. Closing the tab releases the current recording.

## Supported audio and limits

- The demo reads the [same WAV layouts](usage.md#command-line) as the CLI. Use mono or stereo at 44,100 Hz or above. The first audio chunk header must be within the first MiB. The browser's audio player must also support the source format to preview it.
- Mono supports 32–160 kbit/s and stereo supports 32–320 kbit/s at the listed MPEG rates. Higher input rates are downsampled by Granule. Gapless metadata is on by default in the demo. Turn it off for a tag-free stream. Use the CLI or Rust library for ID3 tags.
- One worker runs one serial Rust encoder. It reads at most 16,384 sample times per block. The browser retains the compressed result for playback and download. Memory use therefore grows with MP3 size. Use the CLI for long recordings or low-memory devices.
- The waveform samples peaks in the first input channel. Playback switches use the browser's media controls internally and can have a short seek delay. Use the switch for informal listening comparisons.

## Use the module in another application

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

`openWav` accepts a File or Blob. It returns `info` (input and output rates, channel count, format, byte offset, data size and stride), `duration` in seconds and `encode`. Each encode returns an MP3 Blob. An optional `onProgress` callback receives fractions from 0 to 1. Await completion before reusing a recording. Terminating the worker cancels encoding. Reuse the compiled module across files, with a fresh instance per recording.

## Verify the build

With Node.js 22 or later and FFmpeg on the path, run the following after building the demo.

```sh
cargo build --release --locked --offline --bin granule
node scripts/check-web.mjs
```

The check covers all 48 output profiles, high-rate 24-bit and float input, gapless trimming and invalid data. Native and WebAssembly builds can make slightly different floating-point decisions. Compare decoded signals as well as file sizes. The [native comparison protocol](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/flame-1a4f065/README.md) describes the speech and music corpus.

For the 0.3.0 development build, 16 of 21 speech and music cases matched the native MP3 bytes exactly. The mean ViSQOL audio scores were 4.2647 for WebAssembly and 4.2648 for native Rust. The largest absolute difference was 0.0012. These scores describe this corpus only. See the [per-case measurements](https://github.com/djschilling/granule-mp3/blob/main/benchmarks/wasm/quality.csv).

Both builds used Rust 1.100.0 in release mode on an Apple M5 Pro, with Node.js 22.21.1 hosting the module. For comparison, wrap each verified PCM input from the native protocol in a 16-bit WAV header. Encode with the listed bitrate using `granule --serial` and `recording.encode({ kbps, gapless: false })`. Decode both with FFmpeg to float PCM and verify the 1,105-sample alignment before applying the same SNR and ViSQOL measurements as the native comparison.
