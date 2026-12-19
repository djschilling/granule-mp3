// SPDX-License-Identifier: LGPL-2.0-or-later
import { compare, closeComparison } from './compare.mjs';
import { clock, size } from './format.mjs';
import { sample } from './sample.mjs';

const $ = id => document.getElementById(id);
const audio = $('audio');
const rates = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
for (const n of rates) $('bitrate').add(new Option(n + ' kbps', n));
$('bitrate').value = '96';

function canvas(id) {
  const el = $(id);
  const { width, height } = el.getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  el.width = Math.round(width * scale);
  el.height = Math.round(height * scale);
  const ctx = el.getContext('2d');
  ctx.scale(scale, scale);
  return { ctx, width, height };
}

// A pair of phase-shifted ribbons move to the corners on narrow screens.
function drawWaves() {
  const { ctx, width, height } = canvas('waves');
  const compact = width < 610;
  const span = compact ? width * 0.84 : (width - 320) / 2;
  for (const side of [0, 1]) {
    ctx.save();
    ctx.translate(side * width, compact ? (side ? height - 23 : 23) : height / 2);
    ctx.scale(side ? -1 : 1, (side ? -1 : 1) * (compact ? 0.32 : 1));
    const gradient = ctx.createLinearGradient(0, 0, span, 0);
    gradient.addColorStop(0, '#f83b12');
    gradient.addColorStop(0.35, '#ff5429');
    gradient.addColorStop(0.77, '#ff8b64');
    gradient.addColorStop(1, '#ffbc9800');
    ctx.strokeStyle = gradient;
    ctx.lineWidth = 0.95;
    for (let i = 0; i <= 43; i++) {
      const t = i / 43;
      ctx.beginPath();
      for (let x = 0; x <= span; x++) {
        const u = x / span;
        const ampl = (1 - u ** 1.65) ** 2;
        const y = ampl * (92 * Math.sin(8.7 * u - 1.1 + 2.45 * t + side * 0.42)
          + 32 * Math.sin(16 * u - 3.8 * t + 0.9) + 32 * (t - 0.5));
        ctx.lineTo(x, y);
      }
      ctx.stroke();
    }
    ctx.restore();
  }
}

let worker, file, wavInfo, seconds, levels, source, output;
let busy = false;

function drawSignal() {
  if (!levels) return;
  const { ctx, width, height } = canvas('signal');
  const n = Math.min(levels.length, Math.floor(width / 4));
  const step = width / n;
  const gain = 0.93 / Math.max(0.05, ...levels);
  for (let i = 0; i < n; i++) {
    const amp = Math.max(3, height * gain * levels[Math.floor(i * levels.length / n)]);
    ctx.fillStyle = i / n <= $('seek').valueAsNumber / 1000 ? '#ea401a' : '#c9c8c2';
    ctx.fillRect(i * step, (height - amp) / 2, step - 1.5, amp);
  }
}
new ResizeObserver(() => levels ? drawSignal() : drawWaves()).observe($('panel'));

function playback() {
  const playing = !audio.paused;
  $('play').setAttribute('aria-label', playing ? 'Pause' : 'Play');
  $('play').querySelector('path').setAttribute('d', playing ? 'M6 4h4v16H6zM15 4h4v16h-4z' : 'M7 4v16l13-8Z');
}
function updateTime() {
  if (!levels) return;
  const position = Math.min(audio.currentTime, seconds);
  $('time').textContent = clock(position) + ' / ' + clock(seconds);
  $('seek').value = Math.round(position / seconds * 1000);
  $('seek').setAttribute('aria-valuetext', $('time').textContent);
  drawSignal();
}
function listen() {
  $('error').textContent = '';
  audio.play().catch(error => {
    if (error.name !== 'AbortError') $('error').textContent = 'This browser cannot preview this audio format.';
  });
}
function switchTo(mp3) {
  const next = mp3 ? output : source;
  if (!next || next === audio.src) return;
  const playing = !audio.paused;
  const pos = audio.ended ? 0 : audio.currentTime;
  audio.pause();
  audio.src = next;
  audio.currentTime = pos;
  $('encoded').setAttribute('aria-pressed', mp3);
  $('original').setAttribute('aria-pressed', !mp3);
  if (playing) listen();
}
$('original').onclick = () => switchTo(false);
$('encoded').onclick = () => switchTo(true);
$('play').onclick = () => audio.paused ? listen() : audio.pause();
$('seek').oninput = () => {
  audio.currentTime = seconds * $('seek').valueAsNumber / 1000;
  updateTime();
};
audio.ontimeupdate = updateTime;
audio.onplay = audio.onpause = playback;

function clearResult() {
  switchTo(false);
  if (output) URL.revokeObjectURL(output);
  output = null;
  $('encoded').disabled = true;
  $('download').removeAttribute('href');
  $('download').hidden = $('result').hidden = true;
  $('encode').hidden = false;
}
function encoding(active) {
  busy = active;
  $('compare').hidden = !levels;
  $('compare').disabled = active;
  $('bitrate').disabled = $('gapless').disabled = active;
  $('encode').disabled = !levels;
  $('encode').querySelector('span').textContent = active ? 'Cancel' : 'Encode MP3';
  $('progress').value = 0;
  $('progress').hidden = !active;
}
function reset() {
  closeComparison();
  worker?.terminate();
  worker = null;
  audio.pause();
  audio.removeAttribute('src');
  audio.load();
  if (source) URL.revokeObjectURL(source);
  file = levels = source = null;
  clearResult();
  encoding(false);
  for (const option of $('bitrate').options) option.disabled = false;
  $('recording').hidden = true;
  $('drop').hidden = false;
  $('status').textContent = $('error').textContent = '';
  drawWaves();
}
function fail(message) {
  reset();
  $('error').textContent = message;
}
function ready(data) {
  const { info } = data;
  wavInfo = info;
  seconds = data.duration;
  levels = data.levels;
  for (const option of $('bitrate').options) option.disabled = info.channels === 1 && option.value > 160;
  if ($('bitrate').selectedOptions[0].disabled) $('bitrate').value = '160';
  const format = { s16: '16-bit', s24: '24-bit', s24in32: '24-bit', f32: '32-bit float' }[info.format];
  const rate = info.outputRate === info.rate ? info.rate : info.rate + ' → ' + info.outputRate;
  $('details').textContent = [size(file.size), format, rate + ' Hz', info.channels === 1 ? 'Mono' : 'Stereo'].join(' · ');
  source = URL.createObjectURL(file);
  switchTo(false);
  $('player').hidden = false;
  $('status').textContent = 'Ready to encode ' + file.name;
  encoding(false);
  updateTime();
}
function done({ mp3, elapsed }) {
  encoding(false);
  output = URL.createObjectURL(mp3);
  $('download').href = output;
  $('download').download = file.name.replace(/\.wave?$/i, '') + '-' + $('bitrate').value + 'kbps.mp3';
  $('encoded').disabled = false;
  $('sizes').textContent = size(file.size) + ' → ' + size(mp3.size);
  $('speed').textContent = (elapsed / 1000).toFixed(2) + ' s · ' + (seconds * 1000 / Math.max(1, elapsed)).toFixed(1) + '× real time';
  $('result').hidden = $('download').hidden = false;
  $('encode').hidden = true;
  $('status').textContent = 'MP3 ready. Switch between Original and MP3 to compare.';
  switchTo(true);
  $('download').focus({ preventScroll: true });
}
function load(input) {
  reset();
  file = input;
  $('drop').hidden = true;
  $('recording').hidden = false;
  $('player').hidden = true;
  $('name').textContent = file.name;
  $('details').textContent = 'Reading WAV…';
  if (!window.Worker || !window.WebAssembly || location.protocol === 'file:') {
    fail('Open the demo over HTTP or HTTPS in a browser with WebAssembly and worker support.');
    return;
  }
  const task = new Worker('./worker.mjs', { type: 'module' });
  worker = task;
  task.onerror = () => {
    if (task === worker) fail('Could not start the encoder. Check that the demo is served over HTTP.');
  };
  task.onmessage = ({ data }) => {
    if (task !== worker) return;
    if (data.type === 'ready') ready(data);
    if (data.type === 'progress') $('progress').value = data.fraction;
    if (data.type === 'done') done(data);
    if (data.type === 'error') fail(data.message);
  };
  task.postMessage({ file });
}
$('bitrate').onchange = $('gapless').onchange = clearResult;
$('remove').onclick = () => { reset(); $('browse').focus(); };
$('encode').onclick = () => {
  if (busy) return load(file);
  encoding(true);
  $('status').textContent = 'Encoding MP3';
  worker.postMessage({ kbps: Number($('bitrate').value), gapless: $('gapless').checked });
};
$('compare').onclick = () => {
  audio.pause();
  compare(file, wavInfo, audio.ended ? 0 : audio.currentTime, Number($('bitrate').value));
};
$('browse').onclick = () => $('file').click();
$('file').onchange = event => {
  const selected = event.target.files[0];
  if (selected) load(selected);
  event.target.value = '';
};
$('sample').onclick = () => load(sample());
document.ondragover = event => {
  event.preventDefault();
  $('panel').classList.add('over');
};
document.ondragleave = event => {
  if (!event.relatedTarget) $('panel').classList.remove('over');
};
document.ondrop = event => {
  event.preventDefault();
  $('panel').classList.remove('over');
  const files = event.dataTransfer.files;
  if (files.length === 1) load(files[0]);
  else $('error').textContent = 'Drop one WAV file at a time.';
};
