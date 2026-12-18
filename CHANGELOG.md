# Changelog

## Unreleased

Granule is an independent Rust port of [FLAME](https://github.com/marcoarment/flame), based on [LAME](https://lame.sourceforge.io/). The port, tests and documentation were developed with extensive AI assistance.

- Encode 16-bit mono or stereo PCM to constant-bitrate MPEG-1 Layer III at 44.1 or 48 kHz in safe Rust. The CLI and `Config::for_input` also accept higher sample rates.
- Follow [FLAME 1a4f065](https://github.com/marcoarment/flame/commit/1a4f0656f9f3759c3ede49cbb3b6e82d6f810f2d) for sparse Huffman regions, trailing zero costs, output-time band weighting and 48 kHz stereo tuning at 64 and 80 kbit/s.
- Stream audio through the `granule-mp3` library or the `granule` CLI, including WAV files and raw PCM pipes.
- Choose serial or parallel encoding with 48 frames of lookahead, reservoir planning and final quantization refinement.
- Check complete tag-free streams with `inspect` and compare the encoder stages against a pinned FLAME build during development.
- Build the library and CLI with Rust 1.91 or later, without third-party crates or C dependencies.
