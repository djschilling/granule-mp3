# Changelog

## Unreleased

Granule is an independent Rust port of [FLAME](https://github.com/marcoarment/flame), based on [LAME](https://lame.sourceforge.io/). The port, tests and documentation were developed with extensive AI assistance.

- Encode 16-bit mono or stereo PCM at 44.1 or 48 kHz to constant-bitrate MPEG-1 Layer III in safe Rust.
- Stream audio through the `granule-mp3` library or the `granule` CLI, including WAV files and raw PCM pipes.
- Choose serial or parallel encoding with 48 frames of lookahead, reservoir planning and final quantization refinement.
- Check complete tag-free streams with `inspect` and compare the encoder stages against a pinned FLAME build during development.

### Migration from earlier development builds

The default Rust API now exposes streaming, configuration, errors and frame inspection. Import `DEFAULT_LOOKAHEAD` directly from `granule_mp3`. The stage modules require the development-only `unstable-internals` feature and may change at any time. `Config::band_edges` is internal.
