import { render } from "takumi-js";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";

const reportDir = path.resolve(import.meta.dir, "..");
const repoRoot = path.resolve(reportDir, "..", "..", "..");
const outDir = path.join(reportDir, "rendered");

const FONT_SANS = "Satoshi";
const FONT_MONO = "OpenMono";

const C = {
  bg: "#111c18",
  surface: "#23372b",
  raised: "#304234",
  well: "#0c1512",
  border: "#3b4f41",
  line: "#2a3a30",
  text: "#c7ceb9",
  sub: "#a8b8aa",
  muted: "#7e9486",
  accent: "#6fb594",
  accentSolid: "#509475",
  accentInk: "#0c1512",
  positive: "#8ec7a7",
  danger: "#e6a0a0",
  warning: "#d8be82",
};

const fonts = [
  {
    name: FONT_SANS,
    weight: 400,
    style: "normal" as const,
    data: await readFile("/home/marvin/.local/share/fonts/Satoshi/Satoshi-Regular.otf"),
  },
  {
    name: FONT_SANS,
    weight: 500,
    style: "normal" as const,
    data: await readFile("/home/marvin/.local/share/fonts/Satoshi/Satoshi-Medium.otf"),
  },
  {
    name: FONT_SANS,
    weight: 700,
    style: "normal" as const,
    data: await readFile("/home/marvin/.local/share/fonts/Satoshi/Satoshi-Bold.otf"),
  },
  {
    name: FONT_MONO,
    weight: 400,
    style: "normal" as const,
    data: await readFile(
      "/home/marvin/.local/share/fonts/OpenMonoKinkyNerd/OpenMonoKinkyNerd-Regular.ttf"
    ),
  },
  {
    name: FONT_MONO,
    weight: 500,
    style: "normal" as const,
    data: await readFile(
      "/home/marvin/.local/share/fonts/OpenMonoKinkyNerd/OpenMonoKinkyNerd-Medium.ttf"
    ),
  },
  {
    name: FONT_MONO,
    weight: 700,
    style: "normal" as const,
    data: await readFile(
      "/home/marvin/.local/share/fonts/OpenMonoKinkyNerd/OpenMonoKinkyNerd-Bold.ttf"
    ),
  },
];

const shots = {
  launcherFull: { file: path.join(reportDir, "01-launcher-icon.png"), w: 1080, h: 2392 },
  launcherCrop: { file: path.join(reportDir, "01b-launcher-icon-crop.png"), w: 260, h: 260 },
  consoleOsaka: { file: path.join(reportDir, "02-console-both-osaka.png"), w: 1080, h: 2392 },
  consoleFlexoki: {
    file: path.join(reportDir, "03-console-both-flexoki-light.png"),
    w: 1080,
    h: 2392,
  },
  unpairedOsaka: { file: path.join(reportDir, "04-unpaired-schematic-osaka.png"), w: 1080, h: 2392 },
  unpairedFlexoki: {
    file: path.join(reportDir, "05-unpaired-schematic-flexoki-light.png"),
    w: 1080,
    h: 2392,
  },
  restoredIdle: { file: path.join(reportDir, "06-restored-idle-osaka.png"), w: 1080, h: 2392 },
  brandIcon: { file: path.join(repoRoot, "docs/brand/omamic-icon-512.png"), w: 512, h: 512 },
  mipmapSquare: { file: "/tmp/omamic-phase5a/ic_launcher.png", w: 192, h: 192 },
  mipmapRound: { file: "/tmp/omamic-phase5a/ic_launcher_round.png", w: 192, h: 192 },
};

const imageInputs = await Promise.all(
  Object.entries(shots).map(async ([key, info]) => ({
    src: key,
    data: await readFile(info.file),
  }))
);

function h(shot: keyof typeof shots, width: number): number {
  const info = shots[shot];
  return Math.round((width * info.h) / info.w);
}

function Eyebrow({ children, tone = C.accent }: { children: string; tone?: string }) {
  return (
    <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
      <div
        style={{
          display: "flex",
          width: 12,
          height: 12,
          borderRadius: 999,
          background: tone,
        }}
      />
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 500,
          fontSize: 18,
          letterSpacing: "0.11em",
          color: tone,
        }}
      >
        {children}
      </div>
    </div>
  );
}

function Header({
  eyebrow,
  title,
  subtitle,
  tone,
}: {
  eyebrow: string;
  title: string;
  subtitle: string;
  tone?: string;
}) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <Eyebrow tone={tone}>{eyebrow}</Eyebrow>
      <div
        style={{
          fontFamily: FONT_SANS,
          fontWeight: 700,
          fontSize: 54,
          lineHeight: 1.04,
          letterSpacing: "-0.035em",
          color: C.text,
        }}
      >
        {title}
      </div>
      <div
        style={{
          fontFamily: FONT_SANS,
          fontWeight: 400,
          fontSize: 23,
          lineHeight: 1.4,
          color: C.sub,
          maxWidth: 1620,
        }}
      >
        {subtitle}
      </div>
    </div>
  );
}

function Footer({ left, right }: { left: string; right: string }) {
  return (
      <div
        style={{
          display: "flex",
          flexDirection: "row",
          justifyContent: "space-between",
          alignItems: "center",
          borderTop: `1px solid ${C.line}`,
          paddingTop: 16,
          marginTop: "auto",
        }}
      >
      <div style={{ display: "flex", flexDirection: "row", alignItems: "center", gap: 12 }}>
        <img
          src="brandIcon"
          style={{
            display: "flex",
            width: 26,
            height: 26,
            borderRadius: 6,
            border: `1px solid ${C.border}`,
          }}
        />
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 400,
            fontSize: 15,
            letterSpacing: "0.06em",
            color: C.muted,
          }}
        >
          {left}
        </div>
      </div>
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 400,
          fontSize: 15,
          letterSpacing: "0.06em",
          color: C.muted,
        }}
      >
        {right}
      </div>
    </div>
  );
}

function Shot({
  src,
  label,
  caption,
  width,
  captionWidth,
}: {
  src: keyof typeof shots;
  label: string;
  caption: string;
  width: number;
  captionWidth?: number;
}) {
  const imageHeight = h(src, width);
  return (
    <div style={{ display: "flex", flexDirection: "column", width, gap: 14 }}>
      <div
        style={{
          display: "flex",
          borderRadius: 28,
          border: `1px solid ${C.border}`,
          background: C.well,
        }}
      >
        <img
          src={src}
          style={{
            display: "flex",
            width,
            height: imageHeight,
            borderRadius: 28,
          }}
        />
      </div>
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 6,
          width: captionWidth ?? width,
        }}
      >
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 500,
            fontSize: 16,
            letterSpacing: "0.09em",
            color: C.accent,
          }}
        >
          {label}
        </div>
        <div
          style={{
            fontFamily: FONT_SANS,
            fontWeight: 400,
            fontSize: 20,
            lineHeight: 1.35,
            color: C.sub,
          }}
        >
          {caption}
        </div>
      </div>
    </div>
  );
}

function Bullet({
  lead,
  children,
}: {
  lead?: string;
  children: string;
}) {
  return (
    <div style={{ display: "flex", flexDirection: "row", alignItems: "flex-start", gap: 14 }}>
      <div
        style={{
          display: "flex",
          width: 8,
          height: 8,
          borderRadius: 999,
          background: C.accent,
          marginTop: 11,
        }}
      />
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 2,
          flex: 1,
        }}
      >
        {lead ? (
          <div
            style={{
              fontFamily: FONT_MONO,
              fontWeight: 500,
              fontSize: 15,
              letterSpacing: "0.05em",
              color: C.text,
            }}
          >
            {lead}
          </div>
        ) : null}
        <div
          style={{
            fontFamily: FONT_SANS,
            fontWeight: 400,
            fontSize: 20,
            lineHeight: 1.38,
            color: C.sub,
          }}
        >
          {children}
        </div>
      </div>
    </div>
  );
}

function NoteCard({
  title,
  bullets,
  width,
}: {
  title: string;
  bullets: string[];
  width: number;
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        gap: 12,
        width,
        padding: 24,
        background: C.surface,
        border: `1px solid ${C.border}`,
        borderRadius: 20,
      }}
    >
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 500,
          fontSize: 16,
          letterSpacing: "0.1em",
          color: C.accent,
        }}
      >
        {title}
      </div>
      <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
        {bullets.map((line) => (
          <div
            style={{
              display: "flex",
              flexDirection: "row",
              alignItems: "flex-start",
              gap: 12,
            }}
          >
            <div
              style={{
                display: "flex",
                width: 6,
                height: 6,
                borderRadius: 999,
                background: C.accent,
                marginTop: 11,
              }}
            />
            <div
              style={{
                display: "flex",
                fontFamily: FONT_SANS,
                fontWeight: 400,
                fontSize: 20,
                lineHeight: 1.38,
                color: C.sub,
                flex: 1,
              }}
            >
              {line}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function MetricCard({
  label,
  value,
  suffix,
  width,
}: {
  label: string;
  value: string;
  suffix: string;
  width: number;
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        gap: 8,
        width,
        padding: 20,
        background: C.surface,
        border: `1px solid ${C.border}`,
        borderRadius: 18,
      }}
    >
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 500,
          fontSize: 15,
          letterSpacing: "0.09em",
          color: C.muted,
        }}
      >
        {label}
      </div>
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 700,
          fontSize: 30,
          lineHeight: 1.1,
          color: C.text,
        }}
      >
        {value}
      </div>
      <div
        style={{
          fontFamily: FONT_MONO,
          fontWeight: 400,
          fontSize: 14,
          lineHeight: 1.35,
          color: C.sub,
        }}
      >
        {suffix}
      </div>
    </div>
  );
}

function Frame({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        width: "100%",
        height: "100%",
        background: C.bg,
        padding: 64,
        gap: 28,
      }}
    >
      {children}
    </div>
  );
}

function renderPage(node: React.ReactElement, width: number, height: number) {
  return render(node, { width, height, fonts, images: imageInputs });
}

await mkdir(outDir, { recursive: true });

// Board 1 / 5: Executive Sign-Off & Asset Lock Summary (1900x1280)
const summaryBoard = (
  <Frame>
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      <Eyebrow>PHASE 5A · IN-APK VISUAL ASSET LOCK</Eyebrow>
      <div
        style={{
          fontFamily: FONT_SANS,
          fontWeight: 700,
          fontSize: 64,
          lineHeight: 1.02,
          letterSpacing: "-0.04em",
          color: C.text,
        }}
      >
        Omamic v0.1 Visual Asset Review
      </div>
      <div
        style={{
          fontFamily: FONT_SANS,
          fontWeight: 400,
          fontSize: 24,
          lineHeight: 1.38,
          color: C.sub,
          maxWidth: 1620,
        }}
      >
        Unified Phosphor Regular iconography, adaptive &amp; Material You monochrome launcher icons,
        and a tokenized unpaired bridge schematic locked into release APKs and verified on A059P.
      </div>
    </div>

    <div style={{ display: "flex", flexDirection: "row", gap: 18 }}>
      <MetricCard
        label="PHOSPHOR ICONOGRAPHY"
        value="14 / 14"
        suffix="Phosphor Regular ImageVectors · 0 Material/UI painterResource"
        width={429}
      />
      <MetricCard
        label="RELEASE APK BUDGET"
        value="23.93 MB"
        suffix="fossRelease +65.4 KB <= 24 MB · playRelease 23.87 MB"
        width={429}
      />
      <MetricCard
        label="TEST & AUDIT GATE"
        value="122 / 122"
        suffix="Unit tests pass · 0 static audit violations · 0 debug leaks"
        width={429}
      />
      <MetricCard
        label="HARDWARE VERIFIED"
        value="A059P QA"
        suffix="Nothing Phone (3a) Pro · Android 17 · beast QUIC 3.3 ms"
        width={429}
      />
    </div>

    <div style={{ display: "flex", flexDirection: "row", gap: 28, flex: 1 }}>
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 14,
          width: 872,
          padding: 26,
          background: C.surface,
          border: `1px solid ${C.border}`,
          borderRadius: 20,
        }}
      >
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 500,
            fontSize: 16,
            letterSpacing: "0.1em",
            color: C.accent,
          }}
        >
          DELIVERABLES LOCKED
        </div>
        <Bullet lead="5A.1 · OmamicIcons">
          14 Phosphor Regular ImageVectors across 16 / 20 / 24 dp optical steps; 18 unused legacy XML
          drawables removed; 3 SessionService notification icons retained.
        </Bullet>
        <Bullet lead="5A.2 · Adaptive & Monochrome App Icon">
          Vector adaptive icon (108x108 viewport, r = 29.29 &lt;= 33 safe circle) + #FFFFFF evenOdd
          monochrome layer + mipmap ic_launcher &amp; ic_launcher_round wired.
        </Bullet>
        <Bullet lead="5A.3 · UnpairedBridgeGraphic">
          148x56 dp tokenized technical schematic (StrokeTokens.graphic = 1.5 dp) dynamically bound
          to ThemeColors across all 25 Omarchy themes with decorative semantics.
        </Bullet>
        <Bullet lead="5A.4 · Automated & Hardware QA">
          122/122 tests incl. OmamicIconsTest, formatKotlin/checkKotlinFormat, static audits,
          apkanalyzer DEX/manifest gate, and A059P dual-theme capture &amp; restore.
        </Bullet>
      </div>

      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 14,
          width: 872,
          padding: 26,
          background: C.surface,
          border: `1px solid ${C.border}`,
          borderRadius: 20,
        }}
      >
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 500,
            fontSize: 16,
            letterSpacing: "0.1em",
            color: C.accent,
          }}
        >
          RELEASE APK &amp; MANIFEST GATE
        </div>

        <div
          style={{
            display: "flex",
            flexDirection: "column",
            background: C.well,
            border: `1px solid ${C.border}`,
            borderRadius: 14,
            padding: 16,
            gap: 10,
          }}
        >
          <div
            style={{
              display: "flex",
              flexDirection: "row",
              borderBottom: `1px solid ${C.line}`,
              paddingBottom: 8,
            }}
          >
            <div style={{ width: 155, fontFamily: FONT_MONO, fontSize: 13, color: C.muted }}>
              VARIANT
            </div>
            <div style={{ width: 175, fontFamily: FONT_MONO, fontSize: 13, color: C.muted }}>
              BEFORE (B)
            </div>
            <div style={{ width: 175, fontFamily: FONT_MONO, fontSize: 13, color: C.muted }}>
              AFTER (B)
            </div>
            <div style={{ flex: 1, fontFamily: FONT_MONO, fontSize: 13, color: C.muted }}>
              DELTA / GATE
            </div>
          </div>

          {[
            {
              variant: "fossRelease",
              before: "23,868,704 B",
              after: "23,934,066 B",
              delta: "+65,362 B · 23.93 MB <= 24 MB",
              tone: C.positive,
            },
            {
              variant: "playRelease",
              before: "23,852,320 B",
              after: "23,871,270 B",
              delta: "+18,950 B · 23.87 MB <= 24 MB",
              tone: C.positive,
            },
            {
              variant: "fossDebug",
              before: "66,589,846 B",
              after: "66,590,451 B",
              delta: "+605 B · dev build",
              tone: C.sub,
            },
          ].map((row) => (
            <div
              style={{
                display: "flex",
                flexDirection: "row",
                alignItems: "center",
                paddingTop: 4,
                paddingBottom: 4,
              }}
            >
              <div
                style={{
                  width: 155,
                  fontFamily: FONT_MONO,
                  fontWeight: 700,
                  fontSize: 15,
                  color: C.text,
                }}
              >
                {row.variant}
              </div>
              <div style={{ width: 175, fontFamily: FONT_MONO, fontSize: 15, color: C.sub }}>
                {row.before}
              </div>
              <div style={{ width: 175, fontFamily: FONT_MONO, fontSize: 15, color: C.text }}>
                {row.after}
              </div>
              <div
                style={{
                  flex: 1,
                  fontFamily: FONT_MONO,
                  fontWeight: 500,
                  fontSize: 14,
                  color: row.tone,
                }}
              >
                {row.delta}
              </div>
            </div>
          ))}
        </div>

        <Bullet lead="Manifest Verification (fossRelease + playRelease)">
          10 declared permissions, omamic:// deep links, adjustResize windowSoftInputMode, and
          SessionService foreground service verified unchanged.
        </Bullet>
        <Bullet lead="Release DEX Hygiene (apkanalyzer)">
          0 DesignSystemHarnessActivity or preview/test-harness references present in either release
          APK; 0 debug resource leaks.
        </Bullet>
      </div>
    </div>

    <Footer
      left="phase-5a · 2026-12-18 · Board 1 / 5"
      right="omamic v0.1 · A059P (API 37) · osaka-jade"
    />
  </Frame>
);
await writeFile(
  path.join(outDir, "phase5a-report-00-summary.png"),
  await renderPage(summaryBoard, 1900, 1280)
);

// Board 2 / 5: Step 5A.2 Adaptive & Monochrome App Icon (1900x1720)
function IconSpecTile({
  src,
  title,
  spec,
  wellBg,
  rounded,
}: {
  src: keyof typeof shots;
  title: string;
  spec: string;
  wellBg: string;
  rounded?: boolean;
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        gap: 14,
        width: 582,
        padding: 22,
        background: C.surface,
        border: `1px solid ${C.border}`,
        borderRadius: 20,
      }}
    >
      <div
        style={{
          display: "flex",
          flexDirection: "row",
          alignItems: "center",
          gap: 22,
        }}
      >
        <div
          style={{
            display: "flex",
            justifyContent: "center",
            alignItems: "center",
            width: 196,
            height: 196,
            background: wellBg,
            borderRadius: 24,
            border: `1px solid ${C.border}`,
          }}
        >
          <img
            src={src}
            style={{
              display: "flex",
              width: 168,
              height: 168,
              borderRadius: rounded ? 999 : 24,
            }}
          />
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 8, flex: 1 }}>
          <div
            style={{
              fontFamily: FONT_MONO,
              fontWeight: 500,
              fontSize: 15,
              letterSpacing: "0.09em",
              color: C.accent,
            }}
          >
            {title}
          </div>
          <div
            style={{
              fontFamily: FONT_SANS,
              fontWeight: 400,
              fontSize: 20,
              lineHeight: 1.38,
              color: C.sub,
            }}
          >
            {spec}
          </div>
        </div>
      </div>
    </div>
  );
}

const launcherBoard = (
  <Frame>
    <Header
      eyebrow="STEP 5A.2 · ADAPTIVE & MONOCHROME APP ICON (@MIPMAP/IC_LAUNCHER)"
      title="Adaptive & Monochrome App Icon"
      subtitle="Master brand raster, legacy rounded-square and circular xxxhdpi mipmaps, and live Material You monochrome silhouette verified on A059P."
    />
    <div style={{ display: "flex", flexDirection: "row", gap: 44, alignItems: "flex-start" }}>
      <Shot
        src="launcherFull"
        label="A059P · NOTHING OS APP DRAWER"
        caption="Live @mipmap/ic_launcher Material You monochrome rendering inside the A059P app drawer search."
        width={540}
      />
      <div style={{ display: "flex", flexDirection: "column", gap: 24, width: 1188 }}>
        <div style={{ display: "flex", flexDirection: "row", gap: 24 }}>
          <IconSpecTile
            src="brandIcon"
            title="(A) 512X512 BRAND MASTER"
            spec="docs/brand/omamic-icon-512.png · Source artwork on #111C18 well with #1A2B24 reticle, #D3C6AA mic, #549E65 wave arcs."
            wellBg={C.well}
          />
          <IconSpecTile
            src="mipmapSquare"
            title="(B) ROUNDED-SQUARE MIPMAP"
            spec="mipmap-xxxhdpi/ic_launcher.webp (192x192 RGBA) · Pre-masked legacy export with crisp alpha squircle corners."
            wellBg={C.raised}
          />
        </div>
        <div style={{ display: "flex", flexDirection: "row", gap: 24 }}>
          <IconSpecTile
            src="mipmapRound"
            title="(C) CIRCULAR LEGACY MIPMAP"
            spec="mipmap-xxxhdpi/ic_launcher_round.webp (192x192 RGBA) · Circular legacy launcher mask with zero arc clipping."
            wellBg={C.raised}
            rounded
          />
          <IconSpecTile
            src="launcherCrop"
            title="(D) A059P MONOCHROME CROP"
            spec="01b-launcher-icon-crop.png (260x260) · Live Material You monochrome silhouette rendered by Nothing OS."
            wellBg={C.well}
          />
        </div>
        <NoteCard
          title="ADAPTIVE GEOMETRY & OSAKA-JADE TOKENS"
          width={1188}
          bullets={[
            "108x108 adaptive viewport with r = 29.29 <= 33 safe-zone circle keeps all four broadcast arcs intact inside circular, squircle, and teardrop launcher masks.",
            "Osaka-jade brand palette locked: #111C18 background, #1A2B24 reticle ring, #D3C6AA microphone silhouette, and #549E65 wave arcs.",
          ]}
        />
        <NoteCard
          title="MONOCHROME SILHOUETTE & RESOURCE WIRING"
          width={1188}
          bullets={[
            "#FFFFFF evenOdd monochrome path with strokeWidth 3.6 punches out the inner capsule slot cleanly for Android 13+ themed icon tinting.",
            "ic_launcher and ic_launcher_round adaptive XML + mipmap density buckets wired in AndroidManifest.xml and verified in both fossRelease and playRelease.",
          ]}
        />
      </div>
    </div>
    <Footer
      left="phase-5a · 2026-12-18 · Board 2 / 5"
      right="Step 5A.2 · @mipmap/ic_launcher & ic_launcher_round"
    />
  </Frame>
);
await writeFile(
  path.join(outDir, "phase5a-report-01-launcher-brand.png"),
  await renderPage(launcherBoard, 1900, 1720)
);

// Board 3 / 5: Step 5A.1 Unified Phosphor Iconography (1900x2260)
const phosphorBoard = (
  <Frame>
    <Header
      eyebrow="STEP 5A.1 · UNIFIED PHOSPHOR ICONOGRAPHY (LIVE BOTH CHANNELS)"
      title="Unified Phosphor Iconography"
      subtitle="All 14 interactive UI icons standardized to Phosphor Regular ImageVectors across osaka-jade dark and flexoki-light paper themes."
    />
    <div style={{ display: "flex", flexDirection: "row", gap: 60, justifyContent: "center" }}>
      <Shot
        src="consoleOsaka"
        label="LIVE BOTH CHANNELS · OSAKA-JADE (DARK)"
        caption="Microphone LIVE + PC Audio LISTENING (3.3 ms · 48 kHz · 0 drops). SlidersHorizontal (24 dp), CaretDown/CaretRight (16 dp), MicrophoneSlash (20 dp), and SpeakerHigh (20 dp)."
        width={610}
      />
      <Shot
        src="consoleFlexoki"
        label="LIVE BOTH CHANNELS · FLEXOKI-LIGHT (PAPER)"
        caption="Identical 14-icon Phosphor Regular set in flexoki-light paper polarity (3.3 ms · 48 kHz · 0 drops); crisp stroke weight on both blue Mute pad and elevated surfaces."
        width={610}
      />
    </div>
    <div style={{ display: "flex", flexDirection: "row", gap: 28 }}>
      <div
        style={{
          display: "flex",
          flexDirection: "column",
          gap: 14,
          width: 1180,
          padding: 24,
          background: C.surface,
          border: `1px solid ${C.border}`,
          borderRadius: 20,
        }}
      >
        <div
          style={{
            display: "flex",
            flexDirection: "row",
            justifyContent: "space-between",
            alignItems: "center",
          }}
        >
          <div
            style={{
              fontFamily: FONT_MONO,
              fontWeight: 500,
              fontSize: 16,
              letterSpacing: "0.1em",
              color: C.accent,
            }}
          >
            OPTICAL SIZE LADDER &amp; 14-ICON INVENTORY (OMAMICICONS)
          </div>
          <div
            style={{
              fontFamily: FONT_MONO,
              fontWeight: 700,
              fontSize: 14,
              color: C.positive,
            }}
          >
            14 / 14 PHOSPHOR REGULAR · 0 MATERIAL / UI PAINTERRESOURCE
          </div>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          {[
            {
              tier: "iconSm · 16 dp (3)",
              icons: "CaretDown · CaretUp · CaretRight",
              role: "Host dropdown chevrons, collapsible controls, inline row disclosure arrows",
            },
            {
              tier: "iconMd · 20 dp (10)",
              icons:
                "Microphone · MicrophoneSlash · Headphones · SpeakerHigh · X · ArrowClockwise · Copy · Check · Warning · Desktop",
              role: "Channel transport pads, close/retry actions, clipboard feedback, error & host indicators",
            },
            {
              tier: "iconLg · 24 dp (1)",
              icons: "SlidersHorizontal",
              role: "Top-bar Settings & Audio Diagnostics sheet entry button",
            },
          ].map((row) => (
            <div
              style={{
                display: "flex",
                flexDirection: "row",
                alignItems: "flex-start",
                gap: 18,
                padding: 14,
                background: C.well,
                border: `1px solid ${C.line}`,
                borderRadius: 12,
              }}
            >
              <div
                style={{
                  width: 210,
                  fontFamily: FONT_MONO,
                  fontWeight: 700,
                  fontSize: 15,
                  color: C.accent,
                }}
              >
                {row.tier}
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 4, flex: 1 }}>
                <div
                  style={{
                    fontFamily: FONT_MONO,
                    fontWeight: 500,
                    fontSize: 15,
                    color: C.text,
                  }}
                >
                  {row.icons}
                </div>
                <div
                  style={{
                    fontFamily: FONT_SANS,
                    fontWeight: 400,
                    fontSize: 18,
                    color: C.sub,
                  }}
                >
                  {row.role}
                </div>
              </div>
            </div>
          ))}
        </div>
      </div>

      <NoteCard
        title="LEGACY CLEANUP & NOTIFICATION PRESERVATION"
        width={564}
        bullets={[
          "18 unused legacy XML vector drawables pruned from res/drawable/ after migrating every UI icon to OmamicIcons ImageVectors.",
          "3 SessionService foreground notification XML drawables explicitly preserved because Android Notification.Builder requires drawable resource IDs.",
          "Zero Material Icons dependencies and zero painterResource() calls remain anywhere in Compose UI screens.",
        ]}
      />
    </div>
    <Footer
      left="phase-5a · 2026-12-18 · Board 3 / 5"
      right="Step 5A.1 · OmamicIcons (14 Phosphor Regular)"
    />
  </Frame>
);
await writeFile(
  path.join(outDir, "phase5a-report-02-console-phosphor.png"),
  await renderPage(phosphorBoard, 1900, 2260)
);

// Board 4 / 5: Step 5A.3 Unpaired First-Run Technical Schematic (1900x2220)
const unpairedBoard = (
  <Frame>
    <Header
      eyebrow="STEP 5A.3 · UNPAIRED FIRST-RUN TECHNICAL SCHEMATIC (UNPAIREDBRIDGEGRAPHIC)"
      title="Unpaired First-Run Technical Schematic"
      subtitle="Tokenized phone-to-desktop bridge diagram captured on A059P via safe debug preview intent without disturbing active beast pairing."
    />
    <div style={{ display: "flex", flexDirection: "row", gap: 60, justifyContent: "center" }}>
      <Shot
        src="unpairedOsaka"
        label="UNPAIRED PREVIEW · OSAKA-JADE"
        caption="Captured via DesignSystemHarnessActivity --ez preview_unpaired true. Accent dashed uplink + muted dashed return path over #0C1512 well fill."
        width={610}
      />
      <Shot
        src="unpairedFlexoki"
        label="UNPAIRED PREVIEW · FLEXOKI-LIGHT"
        caption="Same UnpairedBridgeGraphic composable adapts seamlessly to paper-light polarity with blue accent uplink and high-contrast slate monitor strokes."
        width={610}
      />
    </div>
    <div style={{ display: "flex", flexDirection: "row", gap: 28 }}>
      <NoteCard
        title="TOKENIZED GEOMETRY & DYNAMIC THEMECOLORS"
        width={872}
        bullets={[
          "148x56 dp schematic bounds tokenized in GeometryTokens.kt with StrokeTokens.graphic = 1.5 dp matching the console card hairline rhythm.",
          "Dynamic ThemeColors binding drives phone/monitor fills, border strokes, and bidirectional dashed arrows across all 25 Omarchy themes with zero theme branches.",
          "Zero raw Color(...) hex literals and zero raw .dp literals inside the composable.",
        ]}
      />
      <NoteCard
        title="ACCESSIBILITY & SAFE HARNESS CAPTURE"
        width={872}
        bullets={[
          "clearAndSetSemantics {} marks UnpairedBridgeGraphic purely decorative so TalkBack reads 'Connect your computer' without redundant vector noise.",
          "Verified on A059P using DesignSystemHarnessActivity --ez preview_unpaired true in debug build, keeping beast pairing credentials intact.",
          "Release apkanalyzer DEX audit confirms 0 DesignSystemHarnessActivity references ship in fossRelease or playRelease.",
        ]}
      />
    </div>
    <Footer
      left="phase-5a · 2026-12-18 · Board 4 / 5"
      right="Step 5A.3 · UnpairedBridgeGraphic"
    />
  </Frame>
);
await writeFile(
  path.join(outDir, "phase5a-report-03-unpaired-schematic.png"),
  await renderPage(unpairedBoard, 1900, 2220)
);

// Board 5 / 5: Step 5A.4 Idle Transport Glyphs & Clean A059P Restoration Proof (1900x1920)
function GateCard({
  title,
  badge,
  items,
}: {
  title: string;
  badge: string;
  items: string[];
}) {
  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        gap: 12,
        width: 1108,
        padding: 24,
        background: C.surface,
        border: `1px solid ${C.border}`,
        borderRadius: 20,
      }}
    >
      <div
        style={{
          display: "flex",
          flexDirection: "row",
          justifyContent: "space-between",
          alignItems: "center",
        }}
      >
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 500,
            fontSize: 16,
            letterSpacing: "0.1em",
            color: C.accent,
          }}
        >
          {title}
        </div>
        <div
          style={{
            fontFamily: FONT_MONO,
            fontWeight: 700,
            fontSize: 14,
            paddingTop: 4,
            paddingBottom: 4,
            paddingLeft: 12,
            paddingRight: 12,
            borderRadius: 999,
            background: C.well,
            border: `1px solid ${C.accentSolid}`,
            color: C.positive,
          }}
        >
          {badge}
        </div>
      </div>
      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        {items.map((item) => (
          <div
            style={{
              display: "flex",
              flexDirection: "row",
              alignItems: "flex-start",
              gap: 12,
            }}
          >
            <div
              style={{
                display: "flex",
                width: 7,
                height: 7,
                borderRadius: 999,
                background: C.positive,
                marginTop: 10,
              }}
            />
            <div
              style={{
                display: "flex",
                fontFamily: FONT_SANS,
                fontWeight: 400,
                fontSize: 20,
                lineHeight: 1.38,
                color: C.sub,
                flex: 1,
              }}
            >
              {item}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

const restoredQaBoard = (
  <Frame>
    <Header
      eyebrow="STEP 5A.4 · IDLE TRANSPORT GLYPHS & CLEAN A059P RESTORATION"
      title="Idle Transport Glyphs & Hardware QA"
      subtitle="A059P restored cleanly to osaka-jade with both channels OFF, Microphone and Headphones resting glyphs crisp, and all automated & release gates verified."
    />
    <div style={{ display: "flex", flexDirection: "row", gap: 44, alignItems: "flex-start" }}>
      <Shot
        src="restoredIdle"
        label="A059P RESTORED · OSAKA-JADE IDLE"
        caption="Microphone (Start Mic) and Headphones (Start PC Audio) resting states paired to beast (QUIC, green dot, OFF / OFF, 3.5 ms · -- · 0 drops)."
        width={620}
      />
      <div style={{ display: "flex", flexDirection: "column", gap: 24, width: 1108 }}>
        <GateCard
          title="1 · STATIC ANTI-PATTERN AUDIT"
          badge="0 VIOLATIONS"
          items={[
            "0 hits across all 5 anti-pattern greps: raw Color(...), raw .dp/.sp literals, Material Icons, UI painterResource, and theme-name branches.",
            "0 emoji characters in application code; git diff --check exits 0 with zero trailing whitespace or conflict markers.",
          ]}
        />
        <GateCard
          title="2 · FORMATTING & UNIT TEST SUITE"
          badge="122 / 122 PASS"
          items={[
            "formatKotlin and checkKotlinFormat pass cleanly across all Android/Kotlin sources.",
            "122 / 122 unit tests pass including OmamicIconsTest validating all 14 Phosphor Regular ImageVector definitions and bounding geometry.",
          ]}
        />
        <GateCard
          title="3 · RELEASE APK & APKANALYZER GATE"
          badge="CLEAN <= 24 MB"
          items={[
            "fossRelease (23,934,066 B = 23.93 MB <= 24 MB) and playRelease (23,871,270 B = 23.87 MB) built cleanly with signed/verified manifests.",
            "apkanalyzer manifest & DEX inspection confirms 0 DesignSystemHarnessActivity or test-harness references in release APKs.",
          ]}
        />
        <GateCard
          title="4 · A059P HARDWARE RESTORATION"
          badge="RESTORED"
          items={[
            "Device returned to osaka-jade dark theme, channels OFF / OFF, active pairing to beast over QUIC intact.",
            "Idle transport pads display Phosphor Regular Microphone (Start Mic) and Headphones (Start PC Audio) with empty graph baseline.",
          ]}
        />
      </div>
    </div>
    <Footer
      left="phase-5a · 2026-12-18 · Board 5 / 5"
      right="Step 5A.4 · Phase 5A QA Sign-Off"
    />
  </Frame>
);
await writeFile(
  path.join(outDir, "phase5a-report-04-restored-idle-qa.png"),
  await renderPage(restoredQaBoard, 1900, 1920)
);

console.log("rendered phase-5a report images to", outDir);
