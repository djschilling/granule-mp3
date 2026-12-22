// SPDX-License-Identifier: LGPL-2.0-or-later
// Transfer mono blocks straight to the encoder worker. No microphone
// samples are copied to the output of this node (no speaker feedback).
const BLOCK = 2048;

class Capture extends AudioWorkletProcessor {
  constructor(options) {
    super(options);
    this.block = new Float32Array(BLOCK);
    this.used = 0;
    this.pending = 0;
    this.closed = false;
    this.port.onmessage = ({ data }) => {
      if (this.closed) return;
      if (data === 'stop') {
        this.closed = true;
        if (this.used) this.send();
        this.port.postMessage('end');
      } else if (data === 'ack') {
        this.pending--;
      }
    };
  }

  send() {
    const samples = this.block.subarray(0, this.used);
    this.port.postMessage(samples, [samples.buffer]);
    this.pending++;
    this.used = 0;
  }

  process(inputs) {
    if (this.closed) return false;
    const input = inputs[0][0];
    if (!input) return true;
    for (let i = 0; i < input.length;) {
      const n = Math.min(input.length - i, BLOCK - this.used);
      this.block.set(input.subarray(i, i + n), this.used);
      this.used += n;
      i += n;
      if (this.used === BLOCK) {
        // Bound queued PCM even if the worker stalls. Never silently drop audio.
        if (this.pending >= 32) {
          this.port.postMessage('overrun');
          this.closed = true;
          return false;
        }
        this.send();
        this.block = new Float32Array(BLOCK);
      }
    }
    return true;
  }
}
registerProcessor('granule-capture', Capture);
