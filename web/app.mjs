// SPDX-License-Identifier: LGPL-2.0-or-later
import { compare, closeComparison } from './compare.mjs';
import { clock, size } from './format.mjs';
import { record } from './recorder.mjs';
import { discardRecording, recoverRecordings } from './recording-store.mjs';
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
let microphone = false;
let session;
let micRate, destination, previewId;
let canRecover = !!(navigator.storage?.getDirectory && navigator.locks && crypto.randomUUID);
const canSave = !!window.showSaveFilePicker;
const recentPeaks = new Float32Array(64);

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
// Changing a canvas backing store during layout can trigger a WebKit resize loop.
new ResizeObserver(() => {
  requestAnimationFrame(() => levels ? drawSignal() : drawWaves());
}).observe($('panel'));

function playback() {
  const playing = !audio.paused;
  $('play').setAttribute('aria-label', playing ? 'Pause' : 'Play');
  $('play').querySelector('path').setAttribute('d', playing ? 'M6 4h4v16H6zM15 4h4v16h-4z' : 'M7 4v16l13-8Z');
}
function updateTime() {
  if (!levels) return;
  const position = Math.min(audio.currentTime, seconds);
  $('time').textContent = seconds < 10
    ? position.toFixed(2) + ' / ' + seconds.toFixed(2) + ' s'
    : clock(position) + ' / ' + clock(seconds);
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
  session?.leave();
  destination = null;
  if (previewId) {
    previewId = null;
    refreshCopies();
  }
  session = null;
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
  $('recording').hidden = true;
  $('drop').hidden = false;
  $('status').textContent = $('error').textContent = '';
  setSource(microphone);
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
  $('download').download = file.name.replace(/\.(?:wave?|rf64)$/i, '') + '-' + $('bitrate').value + 'kbps.mp3';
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
  if (session) return;
  microphone = false;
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
$('bitrate').onchange = $('gapless').onchange = () => { if (!microphone) clearResult(); };
$('remove').onclick = () => { reset(); $(microphone ? 'record' : 'browse').focus(); };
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
  if (!session) $('panel').classList.add('over');
};
document.ondragleave = event => {
  if (!event.relatedTarget) $('panel').classList.remove('over');
};
document.ondrop = event => {
  event.preventDefault();
  $('panel').classList.remove('over');
  if (session) return;
  const files = event.dataTransfer.files;
  if (files.length === 1) load(files[0]);
  else $('error').textContent = 'Drop one WAV file at a time.';
};

function setSource(mic) {
  if (mic !== microphone || !mic) destination = null;
  microphone = mic;
  $('storage').hidden = !mic;
  $('backup-option').hidden = !canRecover;
  $('backup').disabled = false;
  $('chapter').hidden = true;
  $('chapter').textContent = 'Add chapter';
  storageOptions();
  $('error').textContent = '';
  $('input-title').textContent = mic ? 'Mic' : 'WAV';
  $('wav-mode').setAttribute('aria-pressed', !mic);
  $('mic-mode').setAttribute('aria-pressed', mic);
  $('file-prompt').hidden = mic;
  $('mic-prompt').hidden = !mic;
  $('input-mode').hidden = false;
  $('encode').hidden = mic;
  $('record').hidden = !mic;
  $('record').disabled = false;
  $('record').classList.remove('stop');
  $('record').querySelector('span').textContent = 'Start recording';
  $('discard').hidden = $('meter').hidden = true;
  $('mic-hint').hidden = false;
  $('mic-title').textContent = 'Record your voice';
  $('mic-details').textContent = 'Mono · 48 kHz · MP3';
  $('mic-prompt').classList.remove('live');
  $('playback-mode').hidden = mic;
  for (const option of $('bitrate').options) option.disabled = mic && option.value > 160;
  if ($('bitrate').selectedOptions[0].disabled) $('bitrate').value = '160';
}

function drawMeter(peak) {
  recentPeaks.copyWithin(0, 1);
  recentPeaks[recentPeaks.length - 1] = Math.sqrt(peak);
  const { ctx, width, height } = canvas('meter');
  const step = width / recentPeaks.length;
  for (let i = 0; i < recentPeaks.length; i++) {
    const h = Math.max(3, height * recentPeaks[i]);
    ctx.fillStyle = recentPeaks[i] ? '#e44019' : '#d8d6ce';
    ctx.fillRect(i * step, (height - h) / 2, step - 1.5, h);
  }
}

function recorded(data) {
  session = null;
  seconds = data.samples / micRate;
  levels = data.levels;
  const stamp = new Date().toISOString().slice(0, 19).replaceAll(':', '-');
  const name = data.saved || 'Granule-' + stamp + '.mp3';
  $('storage').hidden = true;
  if (data.saved && data.id) deleteCopy(data.id);
  else if (data.backedUp) previewId = data.id;
  $('error').textContent = data.warning || '';
  $('name').textContent = name;
  $('details').textContent = 'Mono · ' + micRate / 1000 + ' kHz · ' + $('bitrate').value + ' kbps';
  $('drop').hidden = $('record').hidden = true;
  $('recording').hidden = $('player').hidden = $('result').hidden = false;
  $('sizes').textContent = size(data.mp3.size);
  $('speed').textContent = data.interrupted ? 'Recording interrupted' :
    data.saved ? 'Saved to file' : 'Recording complete';
  if (previewId) $('speed').textContent += ' · Local copy kept';
  if (data.saved && data.interrupted) $('speed').textContent += ' · Saved to file';
  output = URL.createObjectURL(data.mp3);
  $('download').href = output;
  $('download').download = name;
  $('download').hidden = false;
  $('status').textContent = $('speed').textContent + '. Play or download your MP3.';
  switchTo(true);
  updateTime();
  $('download').focus({ preventScroll: true });
}

function recordingEvent(data) {
  if (data.type === 'error') {
    fail(data.message);
    refreshCopies();
    $('record').focus();
  } else if (data.type === 'started') {
    micRate = data.sampleRate;
    $('chapter').hidden = data.direct && !data.backedUp;
    $('chapter').disabled = true;
    storageProgress(data);
    $('mic-prompt').classList.add('live');
    $('mic-title').textContent = '0:00';
    $('status').textContent = 'Recording';
    $('mic-details').textContent = 'Recording · Mono · ' + $('bitrate').value + ' kbps';
    $('meter').hidden = false;
    recentPeaks.fill(0);
    drawMeter(0);
    $('record').classList.add('stop');
    $('record').querySelector('span').textContent = 'Stop & export';
  } else if (data.type === 'level') {
    if ($('record').disabled) $('record').disabled = $('chapter').disabled = false;
    storageProgress(data);
    const time = clock(data.samples / micRate);
    if ($('mic-title').textContent !== time) $('mic-title').textContent = time;
    drawMeter(data.peak);
  } else if (data.type === 'chapter') {
    $('chapter').textContent = data.count === 255 ? '255 chapters' : 'Add chapter (' + data.count + ')';
    $('chapter').disabled = data.count === 255;
    $('status').textContent = 'Chapter ' + data.count + ' at ' + clock(data.startMs / 1000);
  } else if (data.type === 'stopping') {
    $('chapter').hidden = $('discard').hidden = true;
    $('record').disabled = true;
    $('mic-prompt').classList.remove('live');
    $('mic-details').textContent = $('status').textContent = 'Finishing MP3…';
  } else if (data.type === 'done') {
    recorded(data);
  }
}

$('mic-mode').onclick = () => setSource(true);
$('wav-mode').onclick = () => setSource(false);
$('record').onclick = () => {
  if (session) return session.stop();
  $('error').textContent = '';
  $('input-mode').hidden = $('mic-hint').hidden = true;
  $('discard').hidden = false;
  $('bitrate').disabled = $('gapless').disabled = $('record').disabled = true;
  $('mic-title').textContent = 'Starting microphone…';
  $('mic-details').textContent = $('status').textContent = 'Waiting for microphone access';
  $('backup').disabled = true;
  $('choose-output').hidden = true;
  session = record({
    kbps: Number($('bitrate').value), gapless: $('gapless').checked,
    destination, recovery: canRecover && $('backup').checked,
  }, recordingEvent);
};
$('chapter').onclick = () => session?.chapter();
$('discard').onclick = async () => {
  const deletion = session.cancel();
  session = null;
  reset();
  $('status').textContent = 'Recording discarded';
  $('record').focus();
  try {
    await deletion;
  } catch {
    $('error').textContent = 'Could not delete the local copy. Check local recordings below.';
    refreshCopies();
  }
};

function storageOptions() {
  $('choose-output').hidden = !canSave;
  $('choose-output').textContent = destination ? 'Clear destination' : 'Save directly to file…';
  const backup = canRecover && $('backup').checked;
  $('storage-note').textContent = destination
    ? 'Saving to ' + destination.name + '. File finalized on stop. ' + (backup ? 'Backup removed after saving.' : 'No crash recovery.')
    : backup ? 'Download after stopping. The local copy stays until you delete it or clear site data.'
      : 'In-memory download only. Closing the tab will lose the recording.';
}
function storageProgress(data) {
  const mode = data.direct ? 'Saving to ' + destination.name : data.backedUp ? 'Local copy' : 'In memory';
  const note = [mode, size(data.written), data.direct && data.backedUp ? 'Backup on' : '',
    !data.backedUp && !data.warning ? 'No crash recovery' : '', data.warning].filter(Boolean).join(' · ');
  if ($('storage-note').textContent !== note) $('storage-note').textContent = note;
  if (data.direct && !data.backedUp) $('chapter').hidden = true;
}
$('backup').onchange = storageOptions;
$('choose-output').onclick = async () => {
  $('error').textContent = '';
  try {
    if (destination) destination = null;
    else {
      const file = await window.showSaveFilePicker({
        suggestedName: 'Granule-' + Date.now() + '.mp3',
        types: [{ description: 'MP3 audio', accept: { 'audio/mpeg': ['.mp3'] } }],
      });
      if ((await file.getFile()).size) throw new Error('Choose a new, empty MP3 file.');
      destination = file;
    }
    storageOptions();
  } catch (error) {
    if (error.name !== 'AbortError') $('error').textContent = error.message;
  }
};

async function deleteCopy(id) {
  try {
    await discardRecording(id);
  } catch {
    $('error').textContent = 'Could not delete the local copy. Please try again.';
  }
  refreshCopies();
}

let generation = 0;
async function refreshCopies() {
  const current = ++generation;
  try {
    const copies = await recoverRecordings();
    if (current !== generation) return;
    for (const link of $('copies').querySelectorAll('a')) URL.revokeObjectURL(link.href);
    $('copies').replaceChildren();
    for (const { id, date, mp3 } of copies) {
      if (id === previewId) continue;
      const row = document.createElement('div');
      row.className = 'row';
      const label = document.createElement('span');
      label.textContent = date.toLocaleString() + ' · ' + size(mp3.size);
      const link = document.createElement('a');
      link.textContent = 'Download MP3';
      link.download = 'Granule-' + date.toISOString().slice(0, 19).replaceAll(':', '-') + '.mp3';
      link.href = URL.createObjectURL(mp3);
      const button = document.createElement('button');
      button.textContent = 'Delete';
      button.onclick = () => {
        if (window.confirm('Delete the local copy from ' + date.toLocaleString() + '?')) deleteCopy(id);
      };
      row.append(label, link, button);
      $('copies').append(row);
    }
    $('recovery').hidden = !$('copies').childElementCount;
  } catch {
    $('error').textContent = 'Browser storage unavailable. Local recordings could not be listed.';
  }
}
window.addEventListener('pageshow', async () => {
  if (!canRecover) return;
  // Some private browsing modes expose OPFS but deny access to its root.
  try {
    await navigator.storage.getDirectory();
  } catch {
    canRecover = false;
    $('backup-option').hidden = true;
    if (!session) storageOptions();
    return;
  }
  refreshCopies();
});
window.addEventListener('pagehide', () => {
  if (session) reset();
});
