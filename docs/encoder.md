# How the encoder works

Start with the [streaming API](usage.md) to encode a recording. The examples below use individual stages for tests and experiments. They require the `unstable-internals` feature, which the C comparison harness enables automatically. To run these examples in a separate Rust project, use a checkout with the following path dependency.

```toml
[dependencies]
granule-mp3 = { path = "../granule-mp3", features = ["unstable-internals"] }
```

These modules can change between commits. The examples use small inputs and, where indicated, a single-frame plan.

## Analysis and block switching

The [polyphase filterbank](../src/analysis/filterbank.rs) scales the input for the selected profile, retains 528 samples per channel and advances a 512-sample window by 32 samples at a time. A granule contains 18 time slots of 32 subbands. The [MDCT](../src/analysis/mdct.rs) combines adjacent granules after low-pass filtering. Long, start and stop windows use a 36-point transform and alias reduction. Short windows use three overlapping 12-point transforms.

Use `Analysis` to select blocks by zero-based granule and channel index. Each granule yields 576 spectral lines per channel. `bands` places the three short windows of each scalefactor band next to one another.

```rust
use granule_mp3::{Channels, Config, analysis::{Analysis, Block}};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(44_100, Channels::Stereo, 96)?;
    let mut analysis = Analysis::new(config);
    let mut pcm = [0i16; 2 * 1152];
    pcm[0] = 16000;
    let select = |_, _| Block::Long;
    let mut spectra = analysis.push(&pcm, select)?;
    assert_eq!(spectra.len(), 4);
    spectra.extend(analysis.finish(select));
    assert_eq!(spectra.len(), 8);
    assert_eq!(spectra[0].bands(config).count(), 22);
    Ok(())
}
```

## Psychoacoustics

[Model](../src/psycho/mod.rs) selects blocks automatically. [Attack detection](../src/psycho/attack.rs) looks ahead one granule and may switch both channels in response to a transient on one side. Analysis requires 224 extra samples per channel beyond a full frame. `finish` supplies the missing context and drains the transform.

```rust
use granule_mp3::{Channels, Config, psycho::Model};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(44_100, Channels::Stereo, 96)?;
    let mut model = Model::new(config);
    let mut pcm = vec![0i16; 2 * 2304];
    pcm[2 * 1024] = 30000;
    let mut frames = model.push(&pcm)?;
    frames.extend(model.finish());
    assert_eq!(frames.len(), 3);
    for frame in frames {
        for granule in frame.granules {
            for channel in granule.channels {
                assert_eq!(channel.bands.len(), channel.xmin.len());
                println!("{:?}  {:?}", channel.block, channel.xmin);
            }
        }
    }
    Ok(())
}
```

- `Channel::masks` holds spectral energy and masking thresholds. The [transform](../src/psycho/fft.rs) uses one 1,024-sample window or three 256-sample windows. [Bark partitions](../src/psycho/partition.rs) account for tonality, neighboring frequencies and pre-echo. Initial energy and threshold values are `1e20`.
- `base_xmin` gives each MDCT band's allowed noise energy after the [adaptive hearing threshold](../src/psycho/hearing.rs). The [FLAME masking model](../src/psycho/masking.rs) reduces masking from tonal bands and blends estimates on a logarithmic scale. `xmin` holds 22 values for long windows or 13 groups of three for short windows.
- `Granule::stereo` carries the mid/side masks, side energy fraction and perceptual entropy. The channel spectra are still in left/right order at this point.

## Stereo and band weights

[Processor](../src/stereo/mod.rs) compares perceptual entropy across both granules. With matching block types it chooses mid/side if entropy is lower or equal, or if both granules have less than 5% side energy. `entropy_mode` records the initial decision and `mode` the final one. The mid and side coefficients are the sum and difference divided by √2. Noise thresholds are recomputed for the transformed spectra. The 44.1 and 48 kHz stereo profiles at 64 and 80 kbit/s redistribute diffuse high-frequency energy in long blocks and request low-pass cutoffs of 18.5 and 19 kHz respectively.

[Band weights](../src/stereo/weights.rs) depend on bandwidth, bitrate per channel, tonality, the low-pass filter and the masking threshold. Each band gets an error weight, a penalty for missing energy and an envelope contribution. Silence has an empty band list. At up to 64 kbit/s per channel, the analysis records a mask of steady high bands. The preview uses unscaled penalties. Immediately before solving, both granules use the last granule of the previous output frame. Its coded bands receive a penalty multiplier of 1.35 and its uncoded bands receive 1/1.175. History is retained for short or silent units.

This diagnostic pipeline plans one frame at a time. For full lookahead and final coefficient optimization, use `Encoder`.

```rust
use granule_mp3::{Channels, Config, psycho::Model, stereo::Processor,
                 quantize::{Calibration, Feedback, Frame}, bitstream::Writer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(44_100, Channels::Stereo, 96)?;
    let mut model = Model::new(config);
    let mut stereo = Processor::new(config);
    let mut feedback = Feedback::default();
    let mut writer = Writer::new(config);
    let mut mp3 = Vec::new();
    let mut calibration = Calibration::default();
    let mut last_price = 0.0;
    let mut pcm = vec![0i16; 2 * 2304];
    pcm[2048] = 30000;
    let mut input = model.push(&pcm)?;
    input.extend(model.finish());

    for (i, analysis) in input.into_iter().enumerate() {
        let prepared = stereo.prepare(analysis)?;
        let reservoir = writer.reservoir();
        let budget = reservoir.frame();
        let mut frame = Frame::analyze(config, i as u64, budget, calibration, &prepared.units)?;
        let plan = reservoir.plan(std::slice::from_ref(frame.curve()), last_price, None)?;
        feedback.apply(&mut frame, prepared.steady);
        let output = frame.quantize(&plan, budget.available_bits)?;
        mp3.extend(writer.write_frame(prepared.mode, &output, false)?);
        feedback.observe(&frame, &output);
        calibration.center = frame.next_center();
        calibration.observe(&frame, &output);
        last_price = output.log2_lambda;
    }
    mp3.extend(writer.finish());
    assert_eq!(granule_mp3::inspect(config, &mp3)?.frames, 3);
    Ok(())
}
```

## Bit reservoir and planning

The [reservoir](../src/reservoir.rs) tracks frame slots, padding and up to 511 saved bytes. The first frame has no extra padding byte. The [planner](../src/planner.rs) works backwards over the current frame and normally 48 future frames, with up to 64 supported by the low-level API. Its grid narrows from steps of up to 16 bytes to single bytes. `future_costs[r]` estimates future distortion with `r` bytes left.

```rust
use granule_mp3::{Channels, Config, planner::{Curve, Point}, reservoir::Reservoir};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(48000, Channels::Stereo, 96)?;
    let mut reservoir = Reservoir::new(config);
    let curve = Curve::new(&[
        Point { bits: 2016, distortion: 1.0 },
        Point { bits: 1888, distortion: 9.0 },
    ])?;
    let window = vec![curve; 49];
    let plan = reservoir.plan(&window, 0.0, None)?;
    assert!(plan.target_bits <= reservoir.frame().available_bits);

    // Simulate the number of bits returned by the quantizer.
    let result = reservoir.commit(1891, false)?;
    assert_eq!(result.remaining_bytes, 15);
    assert_eq!(result.drain_post_bits, 5);
    Ok(())
}
```

`plan` leaves the reservoir unchanged. Pass the previous log₂(λ), initially zero, and an optional zero-based reset offset. Use `Some(0)` with `commit(used_bits, true)` to end a segment. A failed commit leaves the budget intact. When using the bitstream writer, let the writer commit the bits.

## Quantization and feedback

[Frame::analyze](../src/quantize/mod.rs) expects one unit per granule and channel in time order. It evaluates rounding choices for each band. The [rate sampler](../src/quantize/rate.rs) evaluates multiple bit prices together and builds a frontier of decreasing bits and increasing distortion. `prices()` gives the associated log₂(λ) values.

```rust
use granule_mp3::{Config, quantize::{Calibration, Frame, QuantizedFrame, Unit},
                 reservoir::Reservoir};

fn quantize_frame(
    config: Config, index: u64, units: &[Unit], reservoir: &mut Reservoir,
    calibration: &mut Calibration, last_price: f64,
) -> Result<QuantizedFrame, Box<dyn std::error::Error>> {
    let budget = reservoir.frame();
    let frame = Frame::analyze(config, index, budget, *calibration, units)?;
    let plan = reservoir.plan(std::slice::from_ref(frame.curve()), last_price, None)?;
    let result = frame.quantize(&plan, budget.available_bits)?;
    reservoir.commit(result.bits, false)?;
    calibration.center = frame.next_center();
    calibration.observe(&frame, &result);
    Ok(result)
}
```

In the streaming encoder, the calibration center advances when a frame enters the queue. Actual rate and distortion update the scale factors only after final quantization. The [solver](../src/quantize/solve.rs) estimates the marginal value of reservoir bits and evaluates promising prices with exact Huffman costs. [RDOQ](../src/quantize/rdoq.rs) tries neighboring quantized values in pairs and `count1` quadruples. [Polishing](../src/quantize/polish.rs) tries alternate scalefactors and region boundaries within budget. For fixed-price experiments, compare `quantize_at` with `rdoq_at`. Neither enforces a bit budget.

## Parallel execution

[ParallelEncoder](../src/encoder/parallel.rs) keeps the 48-frame lookahead and allows four more frames in flight. The caller analyzes PCM, selects stereo mode and writes bytes. Two workers alternate frames. They [precompute](../src/quantize/parallel.rs) at most 20 nonzero steps per band until the next bit price is known. After startup, bands without a missing-energy penalty can wait for that price and often stop at silence. The worker accumulates rate and distortion in serial order. When calibration depends on the outgoing frame, the ordered solver applies the final scales to those totals.

The solver owns planning, RDOQ and reservoir accounting. It sends the next price before quantizing the oldest frame. Finished frames return their spectrum and candidate buffers to the caller. At end of stream, zero-bit, zero-distortion curves fill the remaining planning window after the analysis delay has drained.

## Bitstream

[Writer](../src/bitstream/mod.rs) shares the quantizer's [Huffman region search](../src/quantize/huffman.rs). Cumulative table costs make it possible to move boundaries without recounting each pair. For normal long blocks, the search tries up to three additional splits after runs of at least 16 zero lines. Table zero can then encode the gap without spending bits on silent quadruples. The [packer](../src/bitstream/pack.rs) writes headers, side information, scalefactors, pairs, escape bits, signs and `count1` groups. CRC, mixed blocks and scalefactor reuse (SCFSI) are disabled.

The writer fills unused slots in earlier frames with later audio data and sets `main_data_begin`. A call may return several frames or none. `write_frame` charges the bits to the writer's reservoir. Set `reset` to drain it at a segment boundary. `Writer::finish` returns pending bytes without adding another frame.
