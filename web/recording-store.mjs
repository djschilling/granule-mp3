// SPDX-License-Identifier: LGPL-2.0-or-later
// One private directory per recording. "audio" contains only complete MP3
// frames. The optional prefix is committed separately after the final drain.
const folder = 'granule-recordings-v1';
const pattern = /^(\d{13})-(32|40|48|56|64|80|96|112|128|160)-[a-f0-9-]{36}$/;
const mime = { type: 'audio/mpeg' };

export function recordingId(kbps) {
  return Date.now() + '-' + kbps + '-' + crypto.randomUUID();
}

async function root(create = false) {
  const storage = await navigator.storage.getDirectory();
  return storage.getDirectoryHandle(folder, { create });
}

async function removeRecording(id) {
  if (!pattern.test(id)) throw new Error('Invalid recording name.');
  try {
    await (await root()).removeEntry(id, { recursive: true });
  } catch (error) {
    if (error.name !== 'NotFoundError') throw error;
  }
}

export function discardRecording(id) {
  return navigator.locks.request(folder + id, () => removeRecording(id));
}

export async function recoverRecordings() {
  if (!navigator.storage?.getDirectory || !navigator.locks) return [];
  let dir;
  try {
    dir = await root();
  } catch (error) {
    if (error.name === 'NotFoundError') return [];
    throw error;
  }
  const recordings = [];
  for await (const [id, entry] of dir.entries()) {
    const match = pattern.exec(id);
    if (!match || entry.kind !== 'directory') continue;
    // Never expose or remove a file still in use in another tab.
    await navigator.locks.request(folder + id, { ifAvailable: true }, async lock => {
      if (!lock) return;
      const [, stamp, kbps] = match;
      // 48 kHz MPEG-1 CBR has exactly 144000 * kbps / 48000 bytes per
      // frame. A torn last write must not become part of the download.
      const frame = 3 * Number(kbps);
      let audio, prefix;
      try {
        audio = await (await entry.getFileHandle('audio')).getFile();
        prefix = await (await entry.getFileHandle('prefix')).getFile();
      } catch (error) {
        if (error.name !== 'NotFoundError') throw error;
      }
      if (!audio || audio.size < frame) return removeRecording(id);
      const length = audio.size - audio.size % frame;
      const parts = prefix && length === audio.size ? [prefix, audio] : [audio.slice(0, length)];
      recordings.push({ id, date: new Date(Number(stamp)), mp3: new Blob(parts, mime) });
    });
  }
  return recordings.sort((a, b) => b.date - a.date);
}

// Hold the Web Lock while the worker is alive, until the main thread
// receives the result or terminates the worker.
async function openBackup(id) {
  let release;
  const held = new Promise(resolve => { release = resolve; });
  return new Promise((resolve, reject) => {
    navigator.locks.request(folder + id, async () => {
      const dir = await (await root(true)).getDirectoryHandle(id, { create: true });
      const file = await dir.getFileHandle('audio', { create: true });
      const writer = await file.createSyncAccessHandle();
      resolve({ dir, file, writer, release });
      await held;
    }).catch(reject);
  });
}

export async function openOutput({ id, destination, kbps, offset, sampleRate }) {
  let backup, target;
  const memory = [];
  const pending = [];
  let bytes = 0, written = 0;
  let warning = '';
  if (destination) {
    if ((await destination.getFile()).size) throw new Error('Choose a new, empty MP3 file.');
    target = await destination.createWritable();
  }
  if (id && sampleRate === 48000) {
    try {
      backup = await openBackup(id);
    } catch {
      await removeRecording(id).catch(() => {});
    }
  }
  // With no file API, retain the original in-memory download fallback.
  const inMemory = !backup && !target;
  if (id && !backup) warning = 'Recovery unavailable.';

  async function abort() {
    backup?.writer?.close();
    backup?.release();
    if (target) await target.abort().catch(() => {});
    target = backup = null;
  }

  async function write(chunk, final = false) {
    if (chunk.length) {
      pending.push(chunk);
      bytes += chunk.length;
    }
    // Group about one second of complete frames per disk operation.
    if (!bytes || (!final && bytes < kbps * 125)) return;
    const block = new Uint8Array(bytes);
    let at = 0;
    for (const part of pending) {
      block.set(part, at);
      at += part.length;
    }
    pending.length = bytes = 0;
    if (inMemory) memory.push(block);
    if (backup) {
      try {
        const { writer } = backup;
        if (writer.write(block, { at: written }) !== block.length) throw new Error('Short write');
        writer.flush();
      } catch {
        if (!target) throw new Error('Browser storage is full or unavailable. Check local recordings below.');
        backup.writer.close();
        backup.release();
        backup = null;
        warning = 'Backup stopped. Recording to file only.';
      }
    }
    if (target) {
      try {
        await target.write({ type: 'write', position: offset + written, data: block });
      } catch {
        if (!backup) throw new Error('Cannot write to the selected file. Check free disk space.');
        await target.abort().catch(() => {});
        target = null;
        warning = 'File write failed. Use Download MP3 after stopping.';
      }
    }
    written += block.length;
  }

  async function finish(prefix) {
    let audio;
    if (backup) {
      backup.writer.close();
      backup.writer = null;
      audio = await backup.file.getFile();
      if (prefix.length) {
        try {
          const file = await backup.dir.getFileHandle('prefix', { create: true });
          const writable = await file.createWritable();
          await writable.write(prefix);
          await writable.close();
        } catch {
          warning = 'Only audio frames were backed up.';
        }
      }
    }
    if (target) {
      try {
        if (prefix.length !== offset) {
          // Chapters added during capture grow the header. Reuse the
          // disk-backed MP3 instead of re-encoding or reading it into JS.
          if (!audio) throw new Error('Cannot resize the recording header.');
          await target.write({ type: 'write', position: prefix.length, data: audio });
        }
        if (prefix.length) await target.write({ type: 'write', position: 0, data: prefix });
        await target.close();
        target = null;
        const file = await destination.getFile();
        if (file.size !== prefix.length + written) throw new Error('Incomplete file.');
        return { mp3: new Blob([file], mime), saved: file.name };
      } catch {
        if (!audio) throw new Error('Could not finish saving the MP3. Check the selected file.');
        await target?.abort().catch(() => {});
        target = null;
        warning = 'Could not save to file. Download the MP3 instead.';
      }
    }
    return { mp3: new Blob([prefix, ...(audio ? [audio] : memory)], mime), warning };
  }

  return {
    write, finish, abort,
    get status() { return { backedUp: !!backup, direct: !!target, written, warning }; },
  };
}
