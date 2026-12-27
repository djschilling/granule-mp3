// SPDX-License-Identifier: LGPL-2.0-or-later
//! CPython bindings for the same streaming encoders used by the CLI.
use granule_mp3::{
    Channels, Config, EncodeError, Encoder, ParallelEncoder,
    metadata::{Chapter, MAX_COVER_BYTES, Metadata, Podcast, Tags, gapless_frame},
    wav::{Format, Reader},
};
use pyo3::{
    exceptions::{PyRuntimeError, PyValueError},
    prelude::*,
};
use std::{
    fs::File,
    io::{self, BufReader},
    path::PathBuf,
    sync::Mutex,
};

fn invalid(error: impl ToString) -> PyErr {
    PyValueError::new_err(error.to_string())
}

fn wav_error(error: io::Error) -> PyErr {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => invalid(error),
        _ => error.into(),
    }
}

#[pyfunction]
fn id3(
    tags: [String; 6],
    podcast: Option<[String; 5]>,
    cover: Option<&[u8]>,
    intervals: Vec<(u32, u32, String)>,
) -> PyResult<Vec<u8>> {
    let [title, artist, album, track, year, genre] = &tags;
    let chapters: Vec<_> = intervals
        .iter()
        .map(|(start, end, title)| Chapter {
            start_ms: *start,
            end_ms: *end,
            title,
        })
        .collect();
    Metadata {
        tags: Tags {
            title,
            artist,
            album,
            track,
            year,
            genre,
        },
        podcast: podcast
            .as_ref()
            .map(
                |[feed_url, episode_id, description, category, keywords]| Podcast {
                    feed_url,
                    episode_id,
                    description,
                    category,
                    keywords,
                },
            ),
        chapters: &chapters,
        cover,
    }
    .id3v2()
    .map_err(invalid)
}

enum Mode {
    Serial(Encoder),
    Parallel(ParallelEncoder),
}

struct State {
    encoder: Option<Mode>,
    expected: Option<u64>,
    consumed: u64,
    channels: usize,
    output: Vec<u8>,
}

fn closed() -> PyErr {
    PyRuntimeError::new_err("encoder already finished or failed")
}

impl State {
    fn push(&mut self, pcm: &[f32]) -> PyResult<Vec<u8>> {
        let encoder = self.encoder.as_mut().ok_or_else(closed)?;
        let next = self.consumed + (pcm.len() / self.channels) as u64;
        if self.expected.is_some_and(|n| next > n) {
            return Err(invalid("input exceeds samples_per_channel"));
        }
        let result = match encoder {
            Mode::Serial(e) => e.push_f32(pcm, &mut self.output),
            Mode::Parallel(e) => e.push_f32(pcm, &mut self.output),
        };
        match result {
            Ok(()) => {
                self.consumed = next;
                Ok(std::mem::take(&mut self.output))
            }
            Err(e @ (EncodeError::InvalidSample | EncodeError::IncompletePair)) => Err(invalid(e)),
            Err(e) => {
                self.encoder = None;
                Err(PyRuntimeError::new_err(e.to_string()))
            }
        }
    }
}

// The parallel encoder owns a single-consumer receiver. Never wait for a
// competing Python call while holding the interpreter lock.
#[pyclass(frozen, module = "granule_mp3._native")]
struct Stream(Mutex<State>);

impl Stream {
    fn state(&self) -> PyResult<std::sync::MutexGuard<'_, State>> {
        self.0
            .try_lock()
            .map_err(|_| PyRuntimeError::new_err("encoder busy or unavailable"))
    }
}

#[pymethods]
impl Stream {
    #[new]
    #[pyo3(signature = (rate, channels, bitrate, parallel, samples, gapless, header))]
    fn new(
        rate: u32,
        channels: u8,
        bitrate: u16,
        parallel: Option<bool>,
        samples: Option<u64>,
        gapless: bool,
        header: &[u8],
    ) -> PyResult<Self> {
        let channels = match channels {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            _ => return Err(invalid("expected one or two channels")),
        };
        let config = Config::for_input(rate, channels, bitrate).map_err(invalid)?;
        let mut header = header.to_vec();
        if gapless {
            let count = samples.ok_or_else(|| invalid("gapless requires samples_per_channel"))?;
            header.extend(gapless_frame(config, count).map_err(invalid)?);
        }
        let parallel =
            parallel.unwrap_or_else(|| samples.is_none_or(|n| config.prefers_parallel(n)));
        let mode = if parallel {
            Mode::Parallel(Encoder::parallel(config)?)
        } else {
            Mode::Serial(Encoder::new(config))
        };
        Ok(Self(Mutex::new(State {
            encoder: Some(mode),
            expected: samples,
            consumed: 0,
            channels: channels.count(),
            output: header,
        })))
    }

    fn push(&self, py: Python<'_>, block: &[u8], format: &str) -> PyResult<Vec<u8>> {
        let format = match format {
            "s16le" => Format::S16,
            "s24le" => Format::S24,
            "f32le" => Format::F32,
            _ => return Err(invalid("expected s16le, s24le or f32le")),
        };
        // Immutable bytes stay alive for this call. Decode a whole block
        // before submitting it so invalid PCM can be corrected and retried.
        py.detach(|| {
            let mut state = self.state()?;
            let pcm: Vec<_> = format.decode(block).map_err(invalid)?.collect();
            state.push(&pcm)
        })
    }

    fn finish(&self, py: Python<'_>) -> PyResult<Vec<u8>> {
        py.detach(|| {
            let mut state = self.state()?;
            let mode = state.encoder.take().ok_or_else(closed)?;
            if state.expected.is_some_and(|n| n != state.consumed) {
                return Err(invalid("input shorter than samples_per_channel"));
            }
            if state.consumed == 0 {
                return Err(invalid("empty PCM input"));
            }
            let mut bytes = std::mem::take(&mut state.output);
            match mode {
                Mode::Serial(e) => e.finish(&mut bytes),
                Mode::Parallel(e) => e.finish(&mut bytes),
            }
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
            Ok(bytes)
        })
    }
}

#[pyclass(module = "granule_mp3._native")]
struct Wave(Reader<BufReader<File>>);

#[pymethods]
impl Wave {
    #[new]
    fn new(py: Python<'_>, path: PathBuf) -> PyResult<Self> {
        py.detach(|| {
            let input = BufReader::new(File::open(path)?);
            Reader::new(input).map(Self).map_err(wav_error)
        })
    }

    fn info(&self) -> (u32, usize, u64) {
        (
            self.0.sample_rate(),
            self.0.channels().count(),
            self.0.samples_per_channel(),
        )
    }

    // None marks EOF. An empty byte string is normal during lookahead.
    fn read_into(&mut self, py: Python<'_>, stream: &Stream) -> PyResult<Option<Vec<u8>>> {
        py.detach(|| {
            let mut state = stream.state()?;
            let mut pcm = [0.; 4096];
            let n = self.0.read_samples(&mut pcm).map_err(wav_error)?;
            if n == 0 {
                return Ok(None);
            }
            state.push(&pcm[..n]).map(Some)
        })
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Stream>()?;
    m.add_class::<Wave>()?;
    m.add_function(wrap_pyfunction!(id3, m)?)?;
    m.add("MAX_COVER_BYTES", MAX_COVER_BYTES)
}
