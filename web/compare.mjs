// SPDX-License-Identifier: LGPL-2.0-or-later
import { blindTest, excerpt, prepare, rounds } from './listening.mjs';
import { clock, size } from './format.mjs';
import { player } from './player.mjs';

const $ = id => document.getElementById(id);
const dialog = $('listening');
let session;

function dispose() {
  if (!session) return;
  session.events.abort();
  // Release the button handlers and their references to the decoded audio.
  $('sources').replaceChildren();
  session.worker?.terminate();
  session.context?.close();
  cancelAnimationFrame(session.frame);
  session = null;
}

export function closeComparison() {
  dispose();
  dialog.close();
}
dialog.addEventListener('close', () => { if (!dialog.open) dispose(); });
$('close-compare').onclick = closeComparison;

function controls(current, { tracks, duration }, names, files, preferred, fail) {
  const playback = player(current.context, duration);
  const a = $('ref-a'), b = $('ref-b');
  let active, test, heard;
  const on = (id, event, fn) => $(id).addEventListener(event, fn, { signal: current.events.signal });
  const click = (id, fn) => on(id, 'click', fn);
  const pair = () => [+a.value, +b.value];
  const playing = () => playback.playing && current.context.state === 'running';

  function time() {
    const pos = playback.time();
    $('clip-time').textContent = clock(pos) + ' / ' + clock(duration);
    $('clip-seek').value = Math.floor(pos / duration * 1000);
    $('clip-seek').setAttribute('aria-valuetext', $('clip-time').textContent);
    if (playing()) current.frame = requestAnimationFrame(time);
  }

  function refresh() {
    cancelAnimationFrame(current.frame);
    $('toggle-clip').textContent = playing() ? 'Pause' : 'Play';
    Array.from($('sources').children).forEach((el, i) => el.setAttribute('aria-pressed', i === active));
    if (test && playing()) {
      heard.add(active);
      $('sources').children[active].classList.add('heard');
    }
    $('guess-a').disabled = $('guess-b').disabled = heard.size < 3;
    time();
  }

  // Safari can leave resume() pending until a playback gesture. Retry
  // on the user's click, including after an OS audio interruption.
  function resume() {
    if (current.context.state !== 'running') current.context.resume().catch(fail);
  }
  current.context.addEventListener('statechange', refresh, { signal: current.events.signal });

  function show(mode) {
    for (const id of ['testing', 'setup', 'score']) $(id).hidden = id !== mode;
    const blind = mode === 'testing';
    const indices = blind ? [...pair(), pair()[test.x]] : names.map((_, i) => i);
    playback.setTracks(indices.map(i => tracks[i]));
    $('listen-title').textContent = blind ? 'ABX blind test' : 'Compare bitrates';
    $('sources').replaceChildren();
    indices.forEach((index, i) => {
      const button = document.createElement('button');
      button.textContent = blind ? ['A', 'B', 'X'][i] : names[index];
      const detail = document.createElement('small');
      detail.textContent = blind ? (i === 2 ? 'Unknown' : names[index])
        : size(files[index].size);
      button.append(detail);
      button.onclick = () => {
        resume();
        active = i;
        playback.select(i);
        refresh();
      };
      $('sources').append(button);
    });
    active = 0;
    heard = new Set();
    if (blind) {
      $('trial').textContent = 'Round ' + test.trial + ' of ' + rounds;
      $('steps').replaceChildren(...Array.from({ length: rounds }, (_, i) => {
        const step = document.createElement('span');
        if (i < test.trial) step.className = 'filled';
        return step;
      }));
    }
    refresh();
    $('sources').firstChild.focus({ preventScroll: true });
  }

  function start() {
    test = blindTest();
    show('testing');
  }

  function answer(choice) {
    if (!test || heard.size < 3) return;
    const correct = test.answer(choice);
    if (correct === null) return show('testing');
    test = null;
    $('total').textContent = correct + ' out of ' + rounds + ' correct';
    $('summary').textContent = names[a.value] + ' vs ' + names[b.value] +
      '. Random guessing averages 5 out of 10.';
    show('score');
  }

  click('toggle-clip', () => {
    if (playing()) playback.pause();
    else {
      resume();
      playback.play();
    }
    refresh();
  });
  on('clip-seek', 'input', () => {
    playback.seek($('clip-seek').valueAsNumber * duration / 1000);
    refresh();
  });
  for (const select of [a, b]) {
    select.replaceChildren(...names.map((name, i) => new Option(name, i)));
    on(select.id, 'change', excludeDuplicate);
  }
  function excludeDuplicate() {
    for (const [select, other] of [[a, b], [b, a]]) {
      for (const option of select.options) option.disabled = option.value === other.value;
    }
  }
  b.value = names.indexOf(preferred + ' kbps');
  excludeDuplicate();
  click('start-test', start);
  click('again', start);
  click('quit', () => { test = null; show('setup'); });
  click('back', () => show('setup'));
  click('guess-a', () => answer(0));
  click('guess-b', () => answer(1));
  $('listen-ready').hidden = false;
  show('setup');
}

export async function compare(file, info, position, preferred) {
  const current = { events: new AbortController() };
  session = current;
  $('listen-ready').hidden = true;
  $('listen-title').textContent = 'Compare bitrates';
  $('clip-info').textContent = '';
  $('preparing').textContent = 'Preparing excerpt…';
  $('clip-progress').hidden = false;
  $('clip-progress').value = 0;
  dialog.showModal();
  function fail(error) {
    if (current !== session) return;
    dispose();
    $('listen-ready').hidden = true;
    $('clip-progress').hidden = true;
    $('preparing').textContent = error.message || 'This browser cannot decode the excerpt.';
  }
  try {
    if (!window.AudioContext) throw new Error('This comparison requires a browser with Web Audio.');
    const context = current.context = new AudioContext();
    // Decoding and alignment can finish even if autoplay is blocked.
    context.resume().catch(fail);
    const { clip, start, duration } = await excerpt(file, info, position);
    if (current !== session) return;
    $('clip-info').textContent = 'Loop from ' + clock(start) + ' · ' + duration.toFixed(1) + ' s · Level matched';
    const rates = [...new Set([64, 80, 96, 128, preferred])].sort((a, b) => a - b);
    const worker = current.worker = new Worker('./compare-worker.mjs', { type: 'module' });
    worker.onerror = () => fail(new Error('Cannot start the comparison worker.'));
    worker.onmessage = async ({ data }) => {
      if (current !== session) return;
      if (data.error) return fail(new Error(data.error));
      if (!data.files) {
        $('preparing').textContent = 'Encoding ' + data.kbps + ' kbps…';
        $('clip-progress').value = data.fraction;
        return;
      }
      worker.terminate();
      $('preparing').textContent = 'Aligning playback…';
      try {
        const files = [clip, ...data.files];
        const buffers = await Promise.all(files.map(async blob => context.decodeAudioData(await blob.arrayBuffer())));
        if (current !== session) return;
        const aligned = prepare(buffers);
        $('preparing').textContent = '';
        $('clip-progress').hidden = true;
        controls(current, aligned, ['Original', ...rates.map(n => n + ' kbps')], files, preferred, fail);
      } catch (error) { fail(error); }
    };
    worker.postMessage({ clip, rates });
  } catch (error) { fail(error); }
}
