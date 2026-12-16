#!/usr/bin/env node
import { readdirSync, readFileSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join, basename } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const resDir = join(here, '..', '..', 'android', 'app', 'src', 'main', 'res', 'drawable');

const built = readdirSync(here).filter((f) => f.endsWith('.svg') && !f.startsWith('source'));
let removed = 0;
for (const f of readdirSync(resDir)) {
  const path = join(resDir, f);
  const ours =
    f.endsWith('.xml') &&
    f.startsWith('ic_') &&
    !['ic_stat_omamic.xml', 'ic_launcher_foreground.xml'].includes(f);
  if (ours && !built.includes(f.slice(3, -4) + '.svg')) {
    rmSync(path);
    removed++;
  }
}
for (const f of built) {
  const svg = readFileSync(join(here, f), 'utf8');
  const width = /stroke-width="([\d.]+)"/.exec(svg)?.[1] ?? '1.5';
  const paths = [...svg.matchAll(/<path d="([^"]+)"/g)].map((m) => m[1]);
  if (paths.length === 0) throw new Error(f + ': no paths');
  const body = paths
    .map(
      (d) =>
        '  <path\n      android:pathData="' + d + '"\n      android:strokeColor="#FFFFFF"\n      android:strokeWidth="' + width + '"\n      android:strokeLineCap="round"\n      android:strokeLineJoin="round"\n      android:fillColor="#00000000"/>',
    )
    .join('\n');
  const name = 'ic_' + basename(f, '.svg').replaceAll('-', '_');
  const xml =
    '<?xml version="1.0" encoding="utf-8"?>\n' +
    '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n' +
    '    android:width="24dp"\n    android:height="24dp"\n' +
    '    android:viewportWidth="24"\n    android:viewportHeight="24">\n' +
    body + '\n</vector>\n';
  writeFileSync(join(resDir, name + '.xml'), xml);
}
console.log(`drawables: ${built.length} written, ${removed} stale removed`);
