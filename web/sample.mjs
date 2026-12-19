// SPDX-License-Identifier: LGPL-2.0-or-later
// Original eight-bar loop. Synthesize stereo PCM locally, including the RIFF header.
export function sample() {
  const rate = 44100;
  const beat = 0.42;
  const frames = Math.round(32 * beat * rate);
  const bytes = new ArrayBuffer(44 + frames * 4);
  const view = new DataView(bytes);
  const u32 = (i, n) => view.setUint32(i, n, true);
  const u16 = (i, n) => view.setUint16(i, n, true);
  const label = (i, id) => new Uint8Array(bytes, i, 4).set(new TextEncoder().encode(id));
  label(0, 'RIFF'); u32(4, bytes.byteLength - 8); label(8, 'WAVE'); label(12, 'fmt ');
  u32(16, 16); u16(20, 1); u16(22, 2); u32(24, rate); u32(28, rate * 4);
  u16(32, 4); u16(34, 16); label(36, 'data'); u32(40, frames * 4);

  const chords = [[50, 57, 60, 65], [46, 53, 60, 62], [41, 53, 57, 64], [48, 55, 58, 64]];
  const tune = [0, 2, 1, 3, 2, 1, 3, 2];
  const pitch = note => 2 * Math.PI * 440 * 2 ** ((note - 69) / 12);
  let seed = 43;
  for (let i = 0; i < frames; i++) {
    const time = i / rate;
    const step = Math.floor(2 * time / beat);
    const chord = chords[Math.floor(step / 8) % 4];
    const t = time - step * beat / 2;
    const pulse = t + (step % 4) * beat / 2;
    const bar = t + (step % 8) * beat / 2;
    const bass = Math.sin(pitch(chord[0] - 12) * bar) * Math.sin(Math.PI * bar / (4 * beat));
    const kick = Math.sin(310 * pulse + 14 * (1 - Math.exp(-50 * pulse))) * Math.exp(-16 * pulse);
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const hat = (seed / 2 ** 32 - 0.5) * Math.exp(-65 * t);
    const fade = Math.min(1, (frames - i) / rate * 2, time * 30);
    for (let channel = 0; channel < 2; channel++) {
      let keys = 0;
      for (let echo = 0; echo < 4 && echo <= step; echo++) {
        const age = t + echo * beat / 2;
        const previous = chords[Math.floor((step - echo) / 8) % 4];
        const note = previous[tune[(step - echo) % 8]] + (step - echo >= 32 ? 12 : 0);
        const phase = pitch(note) * age * (channel ? 1.001 : 1);
        keys += (Math.sin(phase) + 0.28 * Math.sin(2.003 * phase)) *
          Math.exp(-9 * age) * Math.min(1, age * 250);
      }
      const mix = 0.24 * bass + 0.32 * kick + 0.16 * hat + 0.27 * keys;
      view.setInt16(44 + 4 * i + 2 * channel, Math.round(30000 * fade * mix), true);
    }
  }
  return new File([bytes], 'Night train.wav', { type: 'audio/wav' });
}
