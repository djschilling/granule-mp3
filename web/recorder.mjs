// SPDX-License-Identifier: LGPL-2.0-or-later
import { recordingId, discardRecording } from './recording-store.mjs';

// One user-initiated session. A pending permission prompt can outlive
// cancellation, so stop even a stream that arrives after disposal.
export function record({ kbps, gapless = true, metadata, destination, recovery }, notify) {
  const id = recovery ? recordingId(kbps) : undefined;
  let context, worker, stream, source, node, timeout;
  let closed = false;
  let stopping = false;
  let interrupted = false;

  function releaseMic() {
    source?.disconnect();
    for (const track of stream?.getTracks() ?? []) track.stop();
  }

  function leave() {
    if (closed) return;
    closed = true;
    clearTimeout(timeout);
    releaseMic();
    node?.disconnect();
    worker?.terminate();
    if (context && context.state !== 'closed') context.close().catch(() => {});
  }

  function fail(message) {
    if (closed) return;
    leave();
    notify({ type: 'error', message });
  }

  function watchInput() {
    clearTimeout(timeout);
    timeout = setTimeout(() => fail('No microphone data received. Check the input device.'), 8000);
  }

  function stop(drain = true) {
    if (closed || stopping || !node) return;
    stopping = true;
    releaseMic();
    notify({ type: 'stopping' });
    if (drain) worker.postMessage({ type: 'stop' });
    clearTimeout(timeout);
    timeout = setTimeout(() => fail('Could not finish the recording. Please try again.'), 60000);
  }

  function interrupt() {
    if (closed || stopping) return;
    interrupted = true;
    stop();
  }

  async function start() {
    if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia) {
      throw new Error('Microphone access requires HTTPS or localhost and a supported browser.');
    }
    if (!window.AudioContext || !window.AudioWorkletNode || !window.Worker || !window.WebAssembly) {
      throw new Error('Microphone recording requires AudioWorklet, WebAssembly and worker support.');
    }
    context = new AudioContext({ sampleRate: 48000 });
    const sampleRate = context.sampleRate;
    worker = new Worker('./record-worker.mjs', { type: 'module' });
    const encoderReady = new Promise(resolve => {
      worker.onerror = () => fail('Could not start the recording worker.');
      worker.onmessage = ({ data }) => {
        if (closed) return;
        if (data.type === 'ready') return resolve(data);
        if (data.type === 'overrun') return stop(false);
        if (data.type === 'error') return fail(data.message);
        if (data.type === 'level') {
          if (stopping) return;
          watchInput();
        }
        if (data.type === 'done') {
          data.interrupted ||= interrupted;
          data.id = id;
          leave();
        }
        notify(data);
      };
      worker.postMessage({ type: 'init', options: { sampleRate, kbps, gapless, metadata, id, destination } });
    });
    const mic = navigator.mediaDevices.getUserMedia({ audio: {
      channelCount: 1, echoCancellation: false, noiseSuppression: false, autoGainControl: false,
    } }).then(input => {
      stream = input;
      if (closed) releaseMic();
      else timeout = setTimeout(() => fail('Could not start the recorder. Please try again.'), 15000);
    });
    const [status] = await Promise.all([
      encoderReady, mic, context.resume(), context.audioWorklet.addModule('./capture-worklet.mjs'),
    ]);
    if (closed) return;
    const track = stream.getAudioTracks()[0];
    if (!track || track.readyState !== 'live') throw new Error('Microphone unavailable.');
    source = context.createMediaStreamSource(stream);
    node = new AudioWorkletNode(context, 'granule-capture', {
      channelCount: 1, channelCountMode: 'explicit', outputChannelCount: [1],
    });
    node.onprocessorerror = () => fail('Microphone processing failed. Please try again.');
    track.onended = interrupt;
    // Mobile browsers can pause Web Audio without ending the input track.
    // Drain the worklet before the no-input watchdog times out.
    context.onstatechange = () => {
      if (context.state === 'interrupted' || context.state === 'suspended') interrupt();
    };
    const port = node.port;
    worker.postMessage({ type: 'connect', port }, [port]);
    source.connect(node).connect(context.destination);
    watchInput();
    notify({ ...status, type: 'started', sampleRate });
  }

  start().catch(error => {
    const reason = {
      NotAllowedError: 'Microphone access was denied. Allow it in your browser settings to record.',
      NotFoundError: 'No microphone found. Connect a microphone and try again.',
      NotReadableError: 'Cannot access the microphone. Check whether another app is using it.',
    };
    fail(reason[error.name] ?? error.message);
  });
  return {
    stop, leave,
    chapter() {
      if (!closed && !stopping) worker.postMessage({ type: 'chapter' });
    },
    async cancel() {
      leave();
      if (id) await discardRecording(id);
    },
  };
}
