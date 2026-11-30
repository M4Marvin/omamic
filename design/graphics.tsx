// Brand graphics generator — bun + takumi-js (bun i takumi-js react, then: bun gen.tsx)
// Outputs: banner-dark/light.svg (1200x300), og.png (1200x630), featureGraphic.png (1024x500)
import { render, renderSvg } from "takumi-js";
import { writeFile } from "node:fs/promises";

const fonts = [
  { name: "Adwaita Sans", data: await readFile("/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf") },
];

import { readFile } from "node:fs/promises";

const mocha = { bg1: "#1E1E2E", bg2: "#181825", text: "#CDD6F4", subtext: "#A6ADC8", overlay: "#6C7086", mauve: "#CBA6F7", green: "#A6E3A1", surface: "#313244" };
const latte = { bg1: "#EFF1F5", bg2: "#E6E9EF", text: "#4C4F69", subtext: "#6C6F85", overlay: "#9CA0B0", mauve: "#8839EF", green: "#40A02B", surface: "#CCD0DA" };

function iconUri(t) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g fill="none" stroke="${t.mauve}" stroke-width="1.8" stroke-linecap="round"><path d="M4.5 7a7.5 7.5 0 0 0 0 6"/><path d="M19.5 7a7.5 7.5 0 0 1 0 6"/></g><rect x="9.5" y="4" width="5" height="9" rx="2.5" fill="${t.text}"/><g fill="none" stroke="${t.text}" stroke-width="1.8" stroke-linecap="round"><path d="M7 10.5a5 5 0 0 0 10 0"/><path d="M12 15.5V19"/><path d="M9 19h6"/></g></svg>`;
  return "data:image/svg+xml;utf8," + encodeURIComponent(svg);
}

const banner = (t) => (
  <div tw="w-full h-full flex items-center" style={{ background: `linear-gradient(105deg, ${t.bg1} 55%, ${t.bg2})`, padding: "0 76px", gap: 34 }}>
    <img src={iconUri(t)} width={112} height={112} />
    <div tw="flex flex-col" style={{ gap: 10 }}>
      <div style={{ fontSize: 92, fontWeight: 700, letterSpacing: "-0.045em", color: t.text, lineHeight: 1 }}>omamic</div>
      <div style={{ fontSize: 31, color: t.subtext }}>Phone mic and speaker for your PC</div>
    </div>
  </div>
);

const og = (t) => (
  <div tw="w-full h-full flex flex-col items-center justify-center" style={{ background: `linear-gradient(160deg, ${t.bg1} 30%, ${t.bg2})`, gap: 22 }}>
    <div style={{ display: "flex", alignItems: "center", gap: 10, border: `1px solid ${t.surface}`, borderRadius: 999, padding: "9px 20px", fontSize: 21, color: t.subtext }}>
      <div style={{ width: 9, height: 9, borderRadius: "50%", background: t.green }} />
      Android + Linux · Local-only · Free forever
    </div>
    <div style={{ display: "flex", alignItems: "center", gap: 26, marginTop: 6 }}>
      <img src={iconUri(t)} width={128} height={128} />
      <div style={{ fontSize: 148, fontWeight: 700, letterSpacing: "-0.05em", color: t.text, lineHeight: 1 }}>omamic</div>
    </div>
    <div style={{ fontSize: 36, color: t.subtext }}>Turn your Android phone into a Linux microphone.</div>
    <div style={{ fontSize: 22, color: t.overlay, marginTop: 18 }}>omamic.m4marvin.com</div>
  </div>
);

const feature = (t) => (
  <div tw="w-full h-full flex items-center justify-center" style={{ background: `linear-gradient(105deg, ${t.bg1} 55%, ${t.bg2})`, gap: 34 }}>
    <img src={iconUri(t)} width={128} height={128} />
    <div tw="flex flex-col" style={{ gap: 12 }}>
      <div style={{ fontSize: 106, fontWeight: 700, letterSpacing: "-0.045em", color: t.text, lineHeight: 1 }}>omamic</div>
      <div style={{ fontSize: 38, color: t.subtext }}>Phone mic and speaker for your PC</div>
    </div>
  </div>
);

await writeFile("banner-dark.svg", await renderSvg(banner(mocha), { width: 1200, height: 300, fonts }));
await writeFile("banner-light.svg", await renderSvg(banner(latte), { width: 1200, height: 300, fonts }));
await writeFile("og.png", await render(og(mocha), { width: 1200, height: 630, fonts }));
await writeFile("featureGraphic.png", await render(feature(mocha), { width: 1024, height: 500, fonts }));
console.log("done");
