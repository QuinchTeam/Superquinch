// Developer-only rasterization of the reviewed vector source. No network,
// package downloads or access to the running application are needed.
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const base = new URL('../apps/desktop/', import.meta.url);
const source = fileURLToPath(new URL('public/mark.svg', base));
const sizes = [16, 24, 32, 48, 64, 128, 256];
const layers = sizes.map(size =>
  execFileSync('rsvg-convert', ['-w', String(size), '-h', String(size), source]),
);
const directory = Buffer.alloc(6 + 16 * layers.length);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(layers.length, 4);
let offset = directory.length;
for (const [i, bytes] of layers.entries()) {
  const entry = 6 + i * 16;
  directory[entry] = directory[entry + 1] = sizes[i] % 256;
  directory.writeUInt16LE(1, entry + 4);
  directory.writeUInt16LE(32, entry + 6);
  directory.writeUInt32LE(bytes.length, entry + 8);
  directory.writeUInt32LE(offset, entry + 12);
  offset += bytes.length;
}
writeFileSync(new URL('src-tauri/icons/icon.png', base), layers.at(-1));
writeFileSync(new URL('src-tauri/icons/icon.ico', base), Buffer.concat([directory, ...layers]));
