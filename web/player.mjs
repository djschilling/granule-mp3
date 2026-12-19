// SPDX-License-Identifier: LGPL-2.0-or-later
// Schedule the entire set on one Web Audio clock. X gets a separate node
// even when it shares A or B's buffer, so every switch takes the same path.
export function player(context, duration) {
  let tracks = [], nodes = [];
  let active = 0, position = 0, start = 0;
  const fade = 0.008;

  function time() {
    if (!nodes.length) return position;
    return (position + Math.max(0, context.currentTime - start)) % duration;
  }

  function volume(node, value, now) {
    const gain = node.gain.gain;
    // Keep fast successive clicks continuous, even on older WebKit.
    const current = gain.value;
    gain.cancelScheduledValues(now);
    gain.setValueAtTime(current, now);
    gain.linearRampToValueAtTime(value, now + fade);
  }

  function pause() {
    position = time();
    const now = context.currentTime;
    for (const node of nodes) {
      volume(node, 0, now);
      node.source.stop(now + fade);
    }
    nodes = [];
  }

  function play() {
    if (nodes.length) return;
    start = context.currentTime + 0.015;
    nodes = tracks.map(({ buffer, offset, gain }, index) => {
      const source = context.createBufferSource();
      source.buffer = buffer;
      source.loop = true;
      source.loopStart = offset;
      source.loopEnd = offset + duration;
      const level = context.createGain();
      level.gain.value = 0;
      level.gain.setValueAtTime(0, start);
      level.gain.linearRampToValueAtTime(index === active ? gain : 0, start + fade);
      source.connect(level).connect(context.destination);
      source.start(start, offset + position);
      return { source, gain: level };
    });
  }

  return {
    time, play, pause,
    get playing() { return nodes.length > 0; },
    setTracks(next) {
      pause();
      tracks = next;
      position = active = 0;
    },
    select(index) {
      active = index;
      if (!nodes.length) return play();
      const now = Math.max(start, context.currentTime);
      nodes.forEach((node, i) => volume(node, i === active ? tracks[i].gain : 0, now));
    },
    seek(seconds) {
      const resume = nodes.length > 0;
      pause();
      position = Math.min(seconds, duration - 1 / context.sampleRate);
      if (resume) play();
    },
  };
}
