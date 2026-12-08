'use strict';

/**
 * Minimal read-only tar extractor (ustar + pax `x`/`g` + GNU `L` long-name headers).
 * Returns regular file entries as `[{ name, data, mode }]`.
 */

function readString(buf, offset, length) {
  const slice = buf.subarray(offset, offset + length);
  const nul = slice.indexOf(0);
  return slice.subarray(0, nul === -1 ? length : nul).toString('utf8');
}

function readOctal(buf, offset, length) {
  const s = readString(buf, offset, length).trim();
  return s ? parseInt(s, 8) : 0;
}

function isZeroBlock(block) {
  for (let i = 0; i < block.length; i++) {
    if (block[i] !== 0) return false;
  }
  return true;
}

function extractTar(buf) {
  const entries = [];
  let offset = 0;
  let pendingPath = null;
  while (offset + 512 <= buf.length) {
    const header = buf.subarray(offset, offset + 512);
    if (isZeroBlock(header)) break;
    const name = readString(header, 0, 100);
    const mode = readOctal(header, 100, 8);
    const size = readOctal(header, 124, 12);
    const type = String.fromCharCode(header[156] || 48);
    const prefix = readString(header, 345, 155);
    const dataStart = offset + 512;
    const padded = Math.ceil(size / 512) * 512;
    const data = buf.subarray(dataStart, dataStart + size);
    offset = dataStart + padded;

    if (type === 'x' || type === 'g') {
      const m = /(?:^|\n)\d+ path=([^\n]*)\n/.exec(data.toString('utf8'));
      if (m) pendingPath = m[1];
      continue;
    }
    if (type === 'L' || type === 'K') {
      pendingPath = data.toString('utf8').replace(/\0+$/, '');
      continue;
    }
    if (type === '0' || type === '\0' || type === '7') {
      entries.push({
        name: pendingPath || (prefix ? `${prefix}/${name}` : name),
        data: Buffer.from(data),
        mode,
      });
    }
    pendingPath = null;
  }
  return entries;
}

module.exports = { extractTar };
