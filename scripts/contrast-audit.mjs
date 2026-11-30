#!/usr/bin/env node
// Release-gate 3: WCAG contrast audit for the Catppuccin Mocha token pairs
// the omamic design actually puts on screen. Run: node scripts/contrast-audit.mjs
const lum = (hex) => {
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(hex.slice(i + 1, i + 3), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const ratio = (a, b) => {
  const [l1, l2] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (l1 + 0.05) / (l2 + 0.05);
};
const M = {
  text: '#CDD6F4', subtext0: '#A6ADC8', crust: '#11111B', base: '#1E1E2E',
  container: '#262637', high: '#2C2C3F', surface0: '#313244',
  lavender: '#B4BEFE', mauve: '#CBA6F7', sky: '#89DCEB', peach: '#FAB387',
  green: '#A6E3A1', red: '#F38BA8',
};
const pairs = [
  ['body on base', M.text, M.base, 'body'],
  ['secondary on base', M.subtext0, M.base, 'body'],
  ['body on container card', M.text, M.container, 'body'],
  ['secondary on container card', M.subtext0, M.container, 'body'],
  ['secondary on surface0', M.subtext0, M.surface0, 'body'],
  ['body on surface0 (orb label)', M.text, M.surface0, 'body'],
  ['lavender on base (links/labels)', M.lavender, M.base, 'large'],
  ['lavender on surface0 (selected)', M.lavender, M.surface0, 'large'],
  ['mauve on base (LIVE label)', M.mauve, M.base, 'body'],
  ['mauve on surface0 (orb ring glyph)', M.mauve, M.surface0, 'large'],
  ['green on container (status line)', M.green, M.container, 'body'],
  ['sky on base', M.sky, M.base, 'body'],
  ['peach on base (MUTED label)', M.peach, M.base, 'body'],
  ['red on base (errors)', M.red, M.base, 'body'],
  ['crust on lavender (filled CTA)', M.crust, M.lavender, 'body'],
  ['crust on peach (muted pill)', M.crust, M.peach, 'body'],
  ['crust on mauve (live fill)', M.crust, M.mauve, 'body'],
  ['crust on green', M.crust, M.green, 'body'],
  ['crust on red', M.crust, M.red, 'body'],
  ['crust on sky', M.crust, M.sky, 'body'],
  ['onPrimaryContainer on primaryContainer', '#C4CEFF', '#313450', 'body'],
];
let fail = 0;
for (const [name, ink, bg, size] of pairs) {
  const r = ratio(ink, bg);
  const need = size === 'body' ? 4.5 : 3.0;
  const ok = r >= need;
  if (!ok) fail++;
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${r.toFixed(2)}:1  (need ${need})  ${name}`);
}
console.log(fail === 0 ? '\nALL PAIRS PASS' : `\n${fail} FAILURES`);
process.exit(fail === 0 ? 0 : 1);
