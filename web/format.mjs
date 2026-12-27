// SPDX-License-Identifier: LGPL-2.0-or-later
export const size = n => n < 1e6 ? (n / 1000).toFixed(1) + ' KB' : (n / 1e6).toFixed(2) + ' MB';
export function clock(n) {
  const pad = x => String(Math.floor(x % 60)).padStart(2, '0');
  const minutes = n < 3600 ? Math.floor(n / 60) : Math.floor(n / 3600) + ':' + pad(n / 60);
  return minutes + ':' + pad(n);
}
