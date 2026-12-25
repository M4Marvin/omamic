(function (global) {
  'use strict';

  var THEME_KEY = 'omamic-site-theme';
  var DEFAULT_THEME = 'osaka-jade';
  var THEME_EVENT = 'omamic-theme';
  var THEME_WIPE_FROSTED_CLASS = 'theme-wipe-frosted';

  var THEMES = [
  {
    "id": "osaka-jade",
    "name": "Osaka Jade",
    "isLight": false,
    "bg": "#111c18",
    "surface": "#23372b",
    "fg": "#c1c497",
    "accent": "#509475",
    "danger": "#dca19e",
    "positive": "#80bf92",
    "tokens": {
      "bgCanvas": "#111c18",
      "bgSurface": "#23372b",
      "bgSurfaceElevated": "#304234",
      "bgSurfaceSubtle": "#0c1512",
      "borderSubtle": "#263027",
      "borderDefault": "#384134",
      "borderStrong": "#545c48",
      "fgPrimary": "#c1c497",
      "fgSecondary": "#81b8a8",
      "fgMuted": "#6d7f74",
      "accentPrimary": "#509475",
      "accentSubtle": "#2a4637",
      "accentOnPrimary": "#090f0d",
      "statusPositive": "#80bf92",
      "statusPositiveSubtle": "#304a39",
      "statusWarning": "#e5c736",
      "statusWarningSubtle": "#3e4b2d",
      "statusDanger": "#dca19e",
      "statusDangerSubtle": "#3d463b",
      "bezelOuter": "#050908",
      "bezelBorder": "#384134"
    }
  },
  {
    "id": "anduril-bluechip",
    "name": "Anduril Bluechip",
    "isLight": false,
    "bg": "#0a0b0c",
    "surface": "#1a1c1e",
    "fg": "#d6d4cd",
    "accent": "#3d7bff",
    "danger": "#f0606e",
    "positive": "#8fa67a",
    "tokens": {
      "bgCanvas": "#0a0b0c",
      "bgSurface": "#1a1c1e",
      "bgSurfaceElevated": "#292b2c",
      "bgSurfaceSubtle": "#060707",
      "borderSubtle": "#222323",
      "borderDefault": "#373736",
      "borderStrong": "#585755",
      "fgPrimary": "#d6d4cd",
      "fgSecondary": "#828385",
      "fgMuted": "#656769",
      "accentPrimary": "#3d7bff",
      "accentSubtle": "#202b42",
      "accentOnPrimary": "#020202",
      "statusPositive": "#8fa67a",
      "statusPositiveSubtle": "#2a2f2b",
      "statusWarning": "#d08a55",
      "statusWarningSubtle": "#332b26",
      "statusDanger": "#f0606e",
      "statusDangerSubtle": "#382629",
      "bezelOuter": "#030303",
      "bezelBorder": "#373736"
    }
  },
  {
    "id": "catppuccin",
    "name": "Catppuccin",
    "isLight": false,
    "bg": "#1e1e2e",
    "surface": "#313244",
    "fg": "#cdd6f4",
    "accent": "#89b4fa",
    "danger": "#f495af",
    "positive": "#a6e3a1",
    "tokens": {
      "bgCanvas": "#1e1e2e",
      "bgSurface": "#313244",
      "bgSurfaceElevated": "#3d3f52",
      "bgSurfaceSubtle": "#161622",
      "borderSubtle": "#333446",
      "borderDefault": "#45465a",
      "borderStrong": "#606479",
      "fgPrimary": "#cdd6f4",
      "fgSecondary": "#979aaa",
      "fgMuted": "#787b8c",
      "accentPrimary": "#89b4fa",
      "accentSubtle": "#3f4761",
      "accentOnPrimary": "#101019",
      "statusPositive": "#a6e3a1",
      "statusPositiveSubtle": "#414b51",
      "statusWarning": "#f6b6ab",
      "statusWarningSubtle": "#4d4452",
      "statusDanger": "#f495af",
      "statusDangerSubtle": "#4c4053",
      "bezelOuter": "#0a0a0f",
      "bezelBorder": "#45465a"
    }
  },
  {
    "id": "catppuccin-latte",
    "name": "Catppuccin Latte",
    "isLight": true,
    "bg": "#eff1f5",
    "surface": "#f9f9fb",
    "fg": "#4c4f69",
    "accent": "#1e66f5",
    "danger": "#c50e35",
    "positive": "#2f751f",
    "tokens": {
      "bgCanvas": "#eff1f5",
      "bgSurface": "#f9f9fb",
      "bgSurfaceElevated": "#ffffff",
      "bgSurfaceSubtle": "#e5e7ed",
      "borderSubtle": "#dbdee4",
      "borderDefault": "#cbcdd6",
      "borderStrong": "#b1b3c0",
      "fgPrimary": "#4c4f69",
      "fgSecondary": "#6b6e79",
      "fgMuted": "#888b96",
      "accentPrimary": "#1e66f5",
      "accentSubtle": "#d6e2fa",
      "accentOnPrimary": "#f5f5f6",
      "statusPositive": "#2f751f",
      "statusPositiveSubtle": "#dce7dc",
      "statusWarning": "#b14023",
      "statusWarningSubtle": "#efdfdd",
      "statusDanger": "#c50e35",
      "statusDangerSubtle": "#f1d8df",
      "bezelOuter": "#d8dae1",
      "bezelBorder": "#cbcdd6"
    }
  },
  {
    "id": "ethereal",
    "name": "Ethereal",
    "isLight": false,
    "bg": "#060b1e",
    "surface": "#131a3a",
    "fg": "#ffcead",
    "accent": "#7d82d9",
    "danger": "#faaaa9",
    "positive": "#92a593",
    "tokens": {
      "bgCanvas": "#060b1e",
      "bgSurface": "#131a3a",
      "bgSurfaceElevated": "#262843",
      "bgSurfaceSubtle": "#040816",
      "borderSubtle": "#24222f",
      "borderDefault": "#3d363d",
      "borderStrong": "#655554",
      "fgPrimary": "#ffcead",
      "fgSecondary": "#7281b8",
      "fgMuted": "#6d7db6",
      "accentPrimary": "#7d82d9",
      "accentSubtle": "#242b53",
      "accentOnPrimary": "#030610",
      "statusPositive": "#92a593",
      "statusPositiveSubtle": "#252d46",
      "statusWarning": "#eb8b54",
      "statusWarningSubtle": "#312a3e",
      "statusDanger": "#faaaa9",
      "statusDangerSubtle": "#332e4a",
      "bezelOuter": "#02040a",
      "bezelBorder": "#3d363d"
    }
  },
  {
    "id": "everforest",
    "name": "Everforest",
    "isLight": false,
    "bg": "#2d353b",
    "surface": "#343f44",
    "fg": "#d3c6aa",
    "accent": "#7fbbb3",
    "danger": "#f0b0b1",
    "positive": "#b3c991",
    "tokens": {
      "bgCanvas": "#2d353b",
      "bgSurface": "#343f44",
      "bgSurfaceElevated": "#414a4c",
      "bgSurfaceSubtle": "#21272c",
      "borderSubtle": "#414648",
      "borderDefault": "#525553",
      "borderStrong": "#6c6c65",
      "fgPrimary": "#d3c6aa",
      "fgSecondary": "#a3a8ab",
      "fgMuted": "#80888c",
      "accentPrimary": "#7fbbb3",
      "accentSubtle": "#405356",
      "accentOnPrimary": "#181d20",
      "statusPositive": "#b3c991",
      "statusPositiveSubtle": "#46524f",
      "statusWarning": "#dbbd80",
      "statusWarningSubtle": "#4b514c",
      "statusDanger": "#f0b0b1",
      "statusDangerSubtle": "#4e4f53",
      "bezelOuter": "#0f1214",
      "bezelBorder": "#525553"
    }
  },
  {
    "id": "flexoki-light",
    "name": "Flexoki Light",
    "isLight": true,
    "bg": "#fffcf0",
    "surface": "#fffef9",
    "fg": "#100f0f",
    "accent": "#205ea6",
    "danger": "#b44238",
    "positive": "#626f29",
    "tokens": {
      "bgCanvas": "#fffcf0",
      "bgSurface": "#fffef9",
      "bgSurfaceElevated": "#ffffff",
      "bgSurfaceSubtle": "#f1eee2",
      "borderSubtle": "#e2e0d5",
      "borderDefault": "#cac8be",
      "borderStrong": "#a4a29a",
      "fgPrimary": "#100f0f",
      "fgSecondary": "#767570",
      "fgMuted": "#95938c",
      "accentPrimary": "#205ea6",
      "accentSubtle": "#dbe4ec",
      "accentOnPrimary": "#e5e2d8",
      "statusPositive": "#626f29",
      "statusPositiveSubtle": "#e9eadc",
      "statusWarning": "#9a5820",
      "statusWarningSubtle": "#f1e7db",
      "statusDanger": "#b44238",
      "statusDangerSubtle": "#f4e4de",
      "bezelOuter": "#dedbd0",
      "bezelBorder": "#cac8be"
    }
  },
  {
    "id": "gruvbox",
    "name": "Gruvbox",
    "isLight": false,
    "bg": "#282828",
    "surface": "#3c3836",
    "fg": "#d4be98",
    "accent": "#7daea3",
    "danger": "#f3a6a2",
    "positive": "#b5c07a",
    "tokens": {
      "bgCanvas": "#282828",
      "bgSurface": "#3c3836",
      "bgSurfaceElevated": "#48433e",
      "bgSurfaceSubtle": "#1e1e1e",
      "borderSubtle": "#3d3a35",
      "borderDefault": "#4e4941",
      "borderStrong": "#696153",
      "fgPrimary": "#d4be98",
      "fgSecondary": "#a8a099",
      "fgMuted": "#88807a",
      "accentPrimary": "#7daea3",
      "accentSubtle": "#464b47",
      "accentOnPrimary": "#161616",
      "statusPositive": "#b5c07a",
      "statusPositiveSubtle": "#4d4b40",
      "statusWarning": "#deb36f",
      "statusWarningSubtle": "#53493e",
      "statusDanger": "#f3a6a2",
      "statusDangerSubtle": "#564745",
      "bezelOuter": "#0d0d0d",
      "bezelBorder": "#4e4941"
    }
  },
  {
    "id": "hackerman",
    "name": "Hackerman",
    "isLight": false,
    "bg": "#0b0c16",
    "surface": "#151828",
    "fg": "#ddf7ff",
    "accent": "#82fb9c",
    "danger": "#50f872",
    "positive": "#4fe88f",
    "tokens": {
      "bgCanvas": "#0b0c16",
      "bgSurface": "#151828",
      "bgSurfaceElevated": "#252a39",
      "bgSurfaceSubtle": "#080910",
      "borderSubtle": "#242832",
      "borderDefault": "#394049",
      "borderStrong": "#5b656f",
      "fgPrimary": "#ddf7ff",
      "fgSecondary": "#7b7fa1",
      "fgMuted": "#5f6479",
      "accentPrimary": "#82fb9c",
      "accentSubtle": "#263c3b",
      "accentOnPrimary": "#06060c",
      "statusPositive": "#4fe88f",
      "statusPositiveSubtle": "#1d3536",
      "statusWarning": "#50f7a3",
      "statusWarningSubtle": "#1d3739",
      "statusDanger": "#50f872",
      "statusDangerSubtle": "#1d3732",
      "bezelOuter": "#040407",
      "bezelBorder": "#394049"
    }
  },
  {
    "id": "jade-horse",
    "name": "Jade Horse",
    "isLight": false,
    "bg": "#142620",
    "surface": "#203b31",
    "fg": "#dfede5",
    "accent": "#8bcbb1",
    "danger": "#e6a6aa",
    "positive": "#8bcbb1",
    "tokens": {
      "bgCanvas": "#142620",
      "bgSurface": "#203b31",
      "bgSurfaceElevated": "#2f493f",
      "bgSurfaceSubtle": "#0f1e19",
      "borderSubtle": "#2c3e38",
      "borderDefault": "#41524b",
      "borderStrong": "#61726b",
      "fgPrimary": "#dfede5",
      "fgSecondary": "#91ad9f",
      "fgMuted": "#64887b",
      "accentPrimary": "#8bcbb1",
      "accentSubtle": "#315245",
      "accentOnPrimary": "#0a1713",
      "statusPositive": "#8bcbb1",
      "statusPositiveSubtle": "#2f4f43",
      "statusWarning": "#c5cc91",
      "statusWarningSubtle": "#374f3e",
      "statusDanger": "#e6a6aa",
      "statusDangerSubtle": "#3c4a42",
      "bezelOuter": "#070d0b",
      "bezelBorder": "#41524b"
    }
  },
  {
    "id": "kanagawa",
    "name": "Kanagawa",
    "isLight": false,
    "bg": "#1f1f28",
    "surface": "#223249",
    "fg": "#dcd7ba",
    "accent": "#dcd7ba",
    "danger": "#f39090",
    "positive": "#98bb6c",
    "tokens": {
      "bgCanvas": "#1f1f28",
      "bgSurface": "#223249",
      "bgSurfaceElevated": "#313f52",
      "bgSurfaceSubtle": "#17171e",
      "borderSubtle": "#36353a",
      "borderDefault": "#494748",
      "borderStrong": "#67655f",
      "fgPrimary": "#dcd7ba",
      "fgSecondary": "#999893",
      "fgMuted": "#78788c",
      "accentPrimary": "#dcd7ba",
      "accentSubtle": "#404c5b",
      "accentOnPrimary": "#111116",
      "statusPositive": "#98bb6c",
      "statusPositiveSubtle": "#33454e",
      "statusWarning": "#e6c384",
      "statusWarningSubtle": "#3d4651",
      "statusDanger": "#f39090",
      "statusDangerSubtle": "#3f3f53",
      "bezelOuter": "#0a0a0d",
      "bezelBorder": "#494748"
    }
  },
  {
    "id": "last-horizon",
    "name": "Last Horizon",
    "isLight": false,
    "bg": "#0c0b0c",
    "surface": "#1a191a",
    "fg": "#fafcfb",
    "accent": "#b59790",
    "danger": "#c38b7b",
    "positive": "#87a9b0",
    "tokens": {
      "bgCanvas": "#0c0b0c",
      "bgSurface": "#1a191a",
      "bgSurfaceElevated": "#1f1e1f",
      "bgSurfaceSubtle": "#090809",
      "borderSubtle": "#292829",
      "borderDefault": "#404041",
      "borderStrong": "#666767",
      "fgPrimary": "#fafcfb",
      "fgSecondary": "#878082",
      "fgMuted": "#6c6366",
      "accentPrimary": "#b59790",
      "accentSubtle": "#332e2d",
      "accentOnPrimary": "#060606",
      "statusPositive": "#87a9b0",
      "statusPositiveSubtle": "#2a2e2f",
      "statusWarning": "#968d9c",
      "statusWarningSubtle": "#2c2a2d",
      "statusDanger": "#c38b7b",
      "statusDangerSubtle": "#322928",
      "bezelOuter": "#040404",
      "bezelBorder": "#404041"
    }
  },
  {
    "id": "lumon",
    "name": "Lumon",
    "isLight": false,
    "bg": "#16242d",
    "surface": "#1b2d40",
    "fg": "#d6e2ee",
    "accent": "#8bc9eb",
    "danger": "#7daccf",
    "positive": "#86b7d8",
    "tokens": {
      "bgCanvas": "#16242d",
      "bgSurface": "#1b2d40",
      "bgSurfaceElevated": "#2a3b4e",
      "bgSurfaceSubtle": "#101b21",
      "borderSubtle": "#2d3b44",
      "borderDefault": "#404e57",
      "borderStrong": "#5f6c76",
      "fgPrimary": "#d6e2ee",
      "fgSecondary": "#6697bb",
      "fgMuted": "#647688",
      "accentPrimary": "#8bc9eb",
      "accentSubtle": "#2d465b",
      "accentOnPrimary": "#0b1216",
      "statusPositive": "#86b7d8",
      "statusPositiveSubtle": "#2a4055",
      "statusWarning": "#8bc9eb",
      "statusWarningSubtle": "#2b4358",
      "statusDanger": "#7daccf",
      "statusDangerSubtle": "#293f54",
      "bezelOuter": "#070c0f",
      "bezelBorder": "#404e57"
    }
  },
  {
    "id": "lupine",
    "name": "Lupine",
    "isLight": true,
    "bg": "#fafafa",
    "surface": "#fdfdfd",
    "fg": "#212121",
    "accent": "#3264eb",
    "danger": "#b400b0",
    "positive": "#4a2fd0",
    "tokens": {
      "bgCanvas": "#fafafa",
      "bgSurface": "#fdfdfd",
      "bgSurfaceElevated": "#ffffff",
      "bgSurfaceSubtle": "#ededed",
      "borderSubtle": "#e0e0e0",
      "borderDefault": "#cacaca",
      "borderStrong": "#a8a8a8",
      "fgPrimary": "#212121",
      "fgSecondary": "#747474",
      "fgMuted": "#929292",
      "accentPrimary": "#3264eb",
      "accentSubtle": "#dde5fa",
      "accentOnPrimary": "#f2f2f2",
      "statusPositive": "#4a2fd0",
      "statusPositiveSubtle": "#e4e0f7",
      "statusWarning": "#0265cb",
      "statusWarningSubtle": "#dae8f6",
      "statusDanger": "#b400b0",
      "statusDangerSubtle": "#f3daf2",
      "bezelOuter": "#dcdcdc",
      "bezelBorder": "#cacaca"
    }
  },
  {
    "id": "matte-black",
    "name": "Matte Black",
    "isLight": false,
    "bg": "#121212",
    "surface": "#1e1e1e",
    "fg": "#bebebe",
    "accent": "#e68e0d",
    "danger": "#da7878",
    "positive": "#ffc107",
    "tokens": {
      "bgCanvas": "#121212",
      "bgSurface": "#1e1e1e",
      "bgSurfaceElevated": "#2b2b2b",
      "bgSurfaceSubtle": "#0d0d0d",
      "borderSubtle": "#272727",
      "borderDefault": "#383838",
      "borderStrong": "#535353",
      "fgPrimary": "#bebebe",
      "fgSecondary": "#858585",
      "fgMuted": "#686868",
      "accentPrimary": "#e68e0d",
      "accentSubtle": "#3e301b",
      "accentOnPrimary": "#090909",
      "statusPositive": "#ffc107",
      "statusPositiveSubtle": "#3e351b",
      "statusWarning": "#d87a7a",
      "statusWarningSubtle": "#382b2b",
      "statusDanger": "#da7878",
      "statusDangerSubtle": "#382b2b",
      "bezelOuter": "#060606",
      "bezelBorder": "#383838"
    }
  },
  {
    "id": "miasma",
    "name": "Miasma",
    "isLight": false,
    "bg": "#222222",
    "surface": "#2c2c2c",
    "fg": "#c2c2b0",
    "accent": "#78824b",
    "danger": "#afa69b",
    "positive": "#93ae93",
    "tokens": {
      "bgCanvas": "#222222",
      "bgSurface": "#2c2c2c",
      "bgSurfaceElevated": "#383837",
      "bgSurfaceSubtle": "#191919",
      "borderSubtle": "#353533",
      "borderDefault": "#454541",
      "borderStrong": "#5f5f58",
      "fgPrimary": "#c2c2b0",
      "fgSecondary": "#929292",
      "fgMuted": "#747474",
      "accentPrimary": "#78824b",
      "accentSubtle": "#383a31",
      "accentOnPrimary": "#121212",
      "statusPositive": "#93ae93",
      "statusPositiveSubtle": "#3a3e3a",
      "statusWarning": "#cc9d81",
      "statusWarningSubtle": "#423c38",
      "statusDanger": "#afa69b",
      "statusDangerSubtle": "#3e3d3b",
      "bezelOuter": "#0b0b0b",
      "bezelBorder": "#454541"
    }
  },
  {
    "id": "nord",
    "name": "Nord",
    "isLight": false,
    "bg": "#2e3440",
    "surface": "#3b4252",
    "fg": "#d8dee9",
    "accent": "#81a1c1",
    "danger": "#e5bfc3",
    "positive": "#bbcfaa",
    "tokens": {
      "bgCanvas": "#2e3440",
      "bgSurface": "#3b4252",
      "bgSurfaceElevated": "#484e5e",
      "bgSurfaceSubtle": "#222730",
      "borderSubtle": "#424854",
      "borderDefault": "#535965",
      "borderStrong": "#6f7580",
      "fgPrimary": "#d8dee9",
      "fgSecondary": "#a8aeb7",
      "fgMuted": "#868d9a",
      "accentPrimary": "#81a1c1",
      "accentSubtle": "#465164",
      "accentOnPrimary": "#191c23",
      "statusPositive": "#bbcfaa",
      "statusPositiveSubtle": "#4d565e",
      "statusWarning": "#ebcb8b",
      "statusWarningSubtle": "#54555a",
      "statusDanger": "#e5bfc3",
      "statusDangerSubtle": "#535462",
      "bezelOuter": "#0f1216",
      "bezelBorder": "#535965"
    }
  },
  {
    "id": "retro-82",
    "name": "Retro 82",
    "isLight": false,
    "bg": "#05182e",
    "surface": "#0a2540",
    "fg": "#f6dcac",
    "accent": "#faa968",
    "danger": "#f9693e",
    "positive": "#4fa9b3",
    "tokens": {
      "bgCanvas": "#05182e",
      "bgSurface": "#0a2540",
      "bgSurfaceElevated": "#1d3449",
      "bgSurfaceSubtle": "#031222",
      "borderSubtle": "#22303d",
      "borderDefault": "#3a434a",
      "borderStrong": "#61625e",
      "fgPrimary": "#f6dcac",
      "fgSecondary": "#4b9691",
      "fgMuted": "#397581",
      "accentPrimary": "#faa968",
      "accentSubtle": "#303a46",
      "accentOnPrimary": "#020c17",
      "statusPositive": "#4fa9b3",
      "statusPositiveSubtle": "#143750",
      "statusWarning": "#faa968",
      "statusWarningSubtle": "#2c3746",
      "statusDanger": "#f9693e",
      "statusDangerSubtle": "#2b2e40",
      "bezelOuter": "#01080f",
      "bezelBorder": "#3a434a"
    }
  },
  {
    "id": "ristretto",
    "name": "Ristretto",
    "isLight": false,
    "bg": "#2c2525",
    "surface": "#3d2f2a",
    "fg": "#e6d9db",
    "accent": "#f38d70",
    "danger": "#ff8da0",
    "positive": "#adda78",
    "tokens": {
      "bgCanvas": "#2c2525",
      "bgSurface": "#3d2f2a",
      "bgSurfaceElevated": "#4b3d38",
      "bgSurfaceSubtle": "#211b1b",
      "borderSubtle": "#423b3b",
      "borderDefault": "#554d4d",
      "borderStrong": "#73696a",
      "fgPrimary": "#e6d9db",
      "fgSecondary": "#9e9898",
      "fgMuted": "#817879",
      "accentPrimary": "#f38d70",
      "accentSubtle": "#5a3e35",
      "accentOnPrimary": "#181414",
      "statusPositive": "#adda78",
      "statusPositiveSubtle": "#4d4735",
      "statusWarning": "#fb9a77",
      "statusWarningSubtle": "#583e35",
      "statusDanger": "#ff8da0",
      "statusDangerSubtle": "#583c3b",
      "bezelOuter": "#0f0c0c",
      "bezelBorder": "#554d4d"
    }
  },
  {
    "id": "rose-pine",
    "name": "Rose Pine",
    "isLight": true,
    "bg": "#faf4ed",
    "surface": "#fdfbf8",
    "fg": "#575279",
    "accent": "#56949f",
    "danger": "#965366",
    "positive": "#286983",
    "tokens": {
      "bgCanvas": "#faf4ed",
      "bgSurface": "#fdfbf8",
      "bgSurfaceElevated": "#ffffff",
      "bgSurfaceSubtle": "#f0eae6",
      "borderSubtle": "#e6e1df",
      "borderDefault": "#d6d0d3",
      "borderStrong": "#bcb6c1",
      "fgPrimary": "#575279",
      "fgSecondary": "#726f7c",
      "fgMuted": "#908d8f",
      "accentPrimary": "#56949f",
      "accentSubtle": "#e2eaea",
      "accentOnPrimary": "#252423",
      "statusPositive": "#286983",
      "statusPositiveSubtle": "#dfe6e7",
      "statusWarning": "#915a3d",
      "statusWarningSubtle": "#eee4de",
      "statusDanger": "#965366",
      "statusDangerSubtle": "#efe3e3",
      "bezelOuter": "#e3dddd",
      "bezelBorder": "#d6d0d3"
    }
  },
  {
    "id": "solitude",
    "name": "Solitude",
    "isLight": false,
    "bg": "#101315",
    "surface": "#1b1e20",
    "fg": "#cacccc",
    "accent": "#798186",
    "danger": "#e2745b",
    "positive": "#9fa5a9",
    "tokens": {
      "bgCanvas": "#101315",
      "bgSurface": "#1b1e20",
      "bgSurfaceElevated": "#1f2224",
      "bgSurfaceSubtle": "#0c0e10",
      "borderSubtle": "#26292b",
      "borderDefault": "#393c3d",
      "borderStrong": "#57595b",
      "fgPrimary": "#cacccc",
      "fgSecondary": "#828489",
      "fgMuted": "#65686e",
      "accentPrimary": "#798186",
      "accentSubtle": "#2a2e30",
      "accentOnPrimary": "#080a0b",
      "statusPositive": "#9fa5a9",
      "statusPositiveSubtle": "#2e3133",
      "statusWarning": "#d9dbdc",
      "statusWarningSubtle": "#36393a",
      "statusDanger": "#e2745b",
      "statusDangerSubtle": "#372a28",
      "bezelOuter": "#050607",
      "bezelBorder": "#393c3d"
    }
  },
  {
    "id": "starship",
    "name": "Starship",
    "isLight": false,
    "bg": "#1c1c1e",
    "surface": "#2c2c2e",
    "fg": "#f5f5f7",
    "accent": "#ff9f0a",
    "danger": "#ff8373",
    "positive": "#ff9f0a",
    "tokens": {
      "bgCanvas": "#1c1c1e",
      "bgSurface": "#2c2c2e",
      "bgSurfaceElevated": "#3c3c3e",
      "bgSurfaceSubtle": "#161618",
      "borderSubtle": "#363638",
      "borderDefault": "#4c4c4e",
      "borderStrong": "#6e6e70",
      "fgPrimary": "#f5f5f7",
      "fgSecondary": "#98989d",
      "fgMuted": "#8e8e93",
      "accentPrimary": "#ff9f0a",
      "accentSubtle": "#4e3e28",
      "accentOnPrimary": "#0e0e10",
      "statusPositive": "#ff9f0a",
      "statusPositiveSubtle": "#4a3c29",
      "statusWarning": "#ffc27a",
      "statusWarningSubtle": "#4a4139",
      "statusDanger": "#ff8373",
      "statusDangerSubtle": "#4a3838",
      "bezelOuter": "#0a0a0b",
      "bezelBorder": "#4c4c4e"
    }
  },
  {
    "id": "tokyo-night",
    "name": "Tokyo Night",
    "isLight": false,
    "bg": "#1a1b26",
    "surface": "#24283b",
    "fg": "#b4bee6",
    "accent": "#7aa2f7",
    "danger": "#ff7a93",
    "positive": "#9ece6a",
    "tokens": {
      "bgCanvas": "#1a1b26",
      "bgSurface": "#24283b",
      "bgSurfaceElevated": "#2f3347",
      "bgSurfaceSubtle": "#13141c",
      "borderSubtle": "#2b2d3b",
      "borderDefault": "#393c4d",
      "borderStrong": "#505469",
      "fgPrimary": "#b4bee6",
      "fgSecondary": "#878eac",
      "fgMuted": "#6b7089",
      "accentPrimary": "#7aa2f7",
      "accentSubtle": "#323c59",
      "accentOnPrimary": "#0e0e14",
      "statusPositive": "#9ece6a",
      "statusPositiveSubtle": "#353f42",
      "statusWarning": "#eb927b",
      "statusWarningSubtle": "#403744",
      "statusDanger": "#ff7a93",
      "statusDangerSubtle": "#433347",
      "bezelOuter": "#09090d",
      "bezelBorder": "#393c4d"
    }
  },
  {
    "id": "vantablack",
    "name": "Vantablack",
    "isLight": false,
    "bg": "#000000",
    "surface": "#1a1a1a",
    "fg": "#ffffff",
    "accent": "#ffffff",
    "danger": "#a4a4a4",
    "positive": "#b6b6b6",
    "tokens": {
      "bgCanvas": "#000000",
      "bgSurface": "#1a1a1a",
      "bgSurfaceElevated": "#2c2c2c",
      "bgSurfaceSubtle": "#090909",
      "borderSubtle": "#1f1f1f",
      "borderDefault": "#383838",
      "borderStrong": "#616161",
      "fgPrimary": "#ffffff",
      "fgSecondary": "#828282",
      "fgMuted": "#7a7a7a",
      "accentPrimary": "#ffffff",
      "accentSubtle": "#3f3f3f",
      "accentOnPrimary": "#070707",
      "statusPositive": "#b6b6b6",
      "statusPositiveSubtle": "#303030",
      "statusWarning": "#b9b9b9",
      "statusWarningSubtle": "#303030",
      "statusDanger": "#a4a4a4",
      "statusDangerSubtle": "#2d2d2d",
      "bezelOuter": "#040404",
      "bezelBorder": "#383838"
    }
  },
  {
    "id": "white",
    "name": "White",
    "isLight": true,
    "bg": "#ffffff",
    "surface": "#f5f5f5",
    "fg": "#000000",
    "accent": "#000000",
    "danger": "#2a2a2a",
    "positive": "#3a3a3a",
    "tokens": {
      "bgCanvas": "#ffffff",
      "bgSurface": "#f5f5f5",
      "bgSurfaceElevated": "#ffffff",
      "bgSurfaceSubtle": "#f0f0f0",
      "borderSubtle": "#e0e0e0",
      "borderDefault": "#c7c7c7",
      "borderStrong": "#9e9e9e",
      "fgPrimary": "#000000",
      "fgSecondary": "#717171",
      "fgMuted": "#808080",
      "accentPrimary": "#000000",
      "accentSubtle": "#cecece",
      "accentOnPrimary": "#e8e8e8",
      "statusPositive": "#3a3a3a",
      "statusPositiveSubtle": "#dbdbdb",
      "statusWarning": "#4a4a4a",
      "statusWarningSubtle": "#dddddd",
      "statusDanger": "#2a2a2a",
      "statusDangerSubtle": "#d8d8d8",
      "bezelOuter": "#dbdbdb",
      "bezelBorder": "#c7c7c7"
    }
  }
];

  var THEME_MAP = Object.create(null);
  for (var i = 0; i < THEMES.length; i++) {
    THEME_MAP[THEMES[i].id] = THEMES[i];
  }

  function getTheme(id) {
    if (id && THEME_MAP[id]) return THEME_MAP[id];
    return THEME_MAP[DEFAULT_THEME] || THEMES[0];
  }

  function readTheme() {
    try {
      var stored = global.localStorage ? global.localStorage.getItem(THEME_KEY) : null;
      if (stored && THEME_MAP[stored]) return stored;
    } catch (e) {
      /* storage unavailable */
    }
    return DEFAULT_THEME;
  }

  function prefersReducedMotion() {
    if (typeof global.matchMedia !== 'function') return false;
    return global.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }

  function buildFaviconSvg(theme) {
    var tk = theme.tokens;
    return (
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32">' +
      '<rect width="32" height="32" rx="7" fill="' + tk.bgCanvas + '"/>' +
      '<circle cx="16" cy="16" r="13.0" fill="none" stroke="' + tk.borderSubtle + '" stroke-width="0.75"/>' +
      '<g transform="translate(16 16) scale(0.45) translate(-32 -32)">' +
      '<circle cx="32" cy="32" r="22.75" fill="none" stroke="' + tk.fgPrimary + '" stroke-width="5.5"/>' +
      '<g transform="rotate(-35 32 32)">' +
      '<rect x="10" y="29.75" width="9" height="4.5" fill="' + tk.fgPrimary + '"/>' +
      '<path d="M 29 24 H 21 A 3.5 3.5 0 0 0 17.5 27.5 V 36.5 A 3.5 3.5 0 0 0 21 40 H 29 Z" fill="' + tk.fgPrimary + '"/>' +
      '<path d="M 32.5 24 H 40.5 A 8 8 0 0 1 40.5 40 H 32.5 Z" fill="' + tk.accentPrimary + '"/>' +
      '</g>' +
      '</g>' +
      '</svg>'
    );
  }

  function paintFavicon(theme) {
    if (typeof document === 'undefined' || !document.head) return;
    var href = 'data:image/svg+xml,' + encodeURIComponent(buildFaviconSvg(theme));
    var existing = document.querySelectorAll('link[rel="icon"][data-theme-icon], link[rel="icon"][type="image/svg+xml"]');
    var link = document.createElement('link');
    link.rel = 'icon';
    link.type = 'image/svg+xml';
    link.setAttribute('data-theme-icon', '');
    link.href = href;
    for (var j = 0; j < existing.length; j++) {
      if (existing[j].parentNode) existing[j].parentNode.removeChild(existing[j]);
    }
    document.head.appendChild(link);
  }

  function paintChrome(theme) {
    if (typeof document === 'undefined' || !document.head) return;
    var meta = document.querySelector('meta[name="theme-color"]');
    if (!meta) {
      meta = document.createElement('meta');
      meta.name = 'theme-color';
      document.head.appendChild(meta);
    }
    meta.content = theme.tokens.bgCanvas;
  }

  var transitionUnlockTimer = 0;

  function applyTheme(id) {
    var theme = getTheme(id);
    if (typeof document === 'undefined') return theme;
    var root = document.documentElement;
    root.classList.add('no-transitions');
    root.dataset.theme = theme.id;

    try {
      if (global.localStorage) global.localStorage.setItem(THEME_KEY, theme.id);
    } catch (e) {
      /* storage unavailable */
    }

    paintFavicon(theme);
    paintChrome(theme);

    try {
      global.dispatchEvent(new CustomEvent(THEME_EVENT, { detail: theme }));
    } catch (e) {
      /* CustomEvent fallback ignored */
    }

    if (typeof global.requestAnimationFrame === 'function') {
      global.requestAnimationFrame(function () {
        global.requestAnimationFrame(function () {
          root.classList.remove('no-transitions');
        });
      });
    } else {
      if (transitionUnlockTimer) global.clearTimeout(transitionUnlockTimer);
      transitionUnlockTimer = global.setTimeout(function () {
        root.classList.remove('no-transitions');
      }, 32);
    }

    return theme;
  }

  function shouldAnimateThemeTransition() {
    return (
      typeof document !== 'undefined' &&
      typeof document.startViewTransition === 'function' &&
      !prefersReducedMotion()
    );
  }

  function switchTheme(id, after, options) {
    var opts = options || {};
    var frosted = Boolean(opts.frosted);
    var update = function () {
      applyTheme(id);
      if (typeof after === 'function') after();
    };

    if (!shouldAnimateThemeTransition()) {
      update();
      return;
    }

    var root = document.documentElement;
    if (frosted) root.classList.add(THEME_WIPE_FROSTED_CLASS);
    var cleanup = function () {
      root.classList.remove(THEME_WIPE_FROSTED_CLASS);
    };

    try {
      var transition = document.startViewTransition(update);
      if (frosted) {
        if (transition && transition.finished && typeof transition.finished.then === 'function') {
          transition.finished.then(cleanup, cleanup);
        } else {
          cleanup();
        }
      }
    } catch (e) {
      update();
      if (frosted) cleanup();
    }
  }

  function indexOfTheme(id) {
    for (var j = 0; j < THEMES.length; j++) {
      if (THEMES[j].id === id) return j;
    }
    return 0;
  }

  function stepTheme(delta) {
    var currentId =
      (typeof document !== 'undefined' && document.documentElement.dataset.theme) || readTheme();
    var idx = indexOfTheme(currentId);
    var nextIdx = ((idx + (delta || 0)) % THEMES.length + THEMES.length) % THEMES.length;
    var next = THEMES[nextIdx];
    switchTheme(next.id);
    return next;
  }

  /* ========================================================================
     Parallelogram Theme Picker Modal
     ======================================================================== */

  var pickerState = {
    isOpen: false,
    focusIndex: 0,
    modal: null,
    stage: null,
    titleText: null,
    titleCount: null,
    restoreFocus: null,
    swipeStartX: null,
    swipeStartY: null,
    swallowClick: false,
  };

  function wrapOffset(index, center, total) {
    var half = Math.floor(total / 2);
    var diff = index - center;
    if (diff > half) diff -= total;
    if (diff < -half) diff += total;
    return diff;
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function buildMeterBars(activeCount, warnStart, mode) {
    var html = '';
    for (var b = 0; b < 12; b++) {
      var cls = 'otp-bar';
      if (b < activeCount) {
        if (mode === 'accent') {
          cls += ' is-accent';
        } else if (b >= warnStart) {
          cls += ' is-warn';
        } else {
          cls += ' is-ok';
        }
      }
      html += '<span class="' + cls + '"></span>';
    }
    return html;
  }

  function buildCardMarkup(theme) {
    var tk = theme.tokens;
    var modeLabel = theme.isLight ? 'LIGHT' : 'DARK';
    var nameEsc = escapeHtml(theme.name);

    return (
      '<div class="otp-card-inner">' +
        '<div class="otp-bench-top">' +
          '<div class="otp-bench-brand">' +
            '<svg width="18" height="18" viewBox="0 0 32 32" aria-hidden="true">' +
              '<rect width="32" height="32" rx="7" fill="' + tk.bgSurfaceSubtle + '"/>' +
              '<g transform="translate(16 16) scale(0.45) translate(-32 -32)">' +
                '<circle cx="32" cy="32" r="22.75" fill="none" stroke="' + tk.fgPrimary + '" stroke-width="5.5"/>' +
                '<g transform="rotate(-35 32 32)">' +
                  '<rect x="10" y="29.75" width="9" height="4.5" fill="' + tk.fgPrimary + '"/>' +
                  '<path d="M 29 24 H 21 A 3.5 3.5 0 0 0 17.5 27.5 V 36.5 A 3.5 3.5 0 0 0 21 40 H 29 Z" fill="' + tk.fgPrimary + '"/>' +
                  '<path d="M 32.5 24 H 40.5 A 8 8 0 0 1 40.5 40 H 32.5 Z" fill="' + tk.accentPrimary + '"/>' +
                '</g>' +
              '</g>' +
            '</svg>' +
            '<span class="otp-bench-name">' + nameEsc + '</span>' +
          '</div>' +
          '<div class="otp-bench-meta">' +
            '<span class="otp-mode-pill">' + modeLabel + '</span>' +
            '<span>QUIC · 48 kHz · 4.8 ms</span>' +
          '</div>' +
        '</div>' +
        '<div class="otp-bench-grid">' +
          '<div class="otp-ch">' +
            '<div class="otp-ch-head">' +
              '<span class="otp-ch-label">CH1 // MIC CAPSULE</span>' +
              '<span class="otp-pill-live">LIVE</span>' +
            '</div>' +
            '<div class="otp-meter-row">' +
              '<div class="otp-bars">' + buildMeterBars(10, 8, 'mic') + '</div>' +
              '<span class="otp-db">-14.2 dBFS</span>' +
            '</div>' +
            '<div class="otp-rail-wrap">' +
              '<div class="otp-rail-meta"><span>DFN3 · EQ WARM</span><span>LOCAL LAN</span></div>' +
              '<div class="otp-rail"><span class="otp-rail-fill"></span></div>' +
            '</div>' +
          '</div>' +
          '<div class="otp-ch otp-ch-monitor">' +
            '<div class="otp-ch-head">' +
              '<span class="otp-ch-label">CH2 // PC AUDIO</span>' +
              '<span class="otp-pill-mon">LISTENING</span>' +
            '</div>' +
            '<div class="otp-meter-row">' +
              '<div class="otp-bars">' + buildMeterBars(8, 12, 'accent') + '</div>' +
              '<span class="otp-db">-18.6 dBFS</span>' +
            '</div>' +
            '<div class="otp-rail-wrap">' +
              '<div class="otp-rail-meta"><span>VOL 100% · DETENT</span><span>PIPEWIRE + WASAPI</span></div>' +
              '<div class="otp-rail"><span class="otp-rail-fill" style="width:54%"></span></div>' +
            '</div>' +
          '</div>' +
        '</div>' +
        '<div class="otp-spec-strip">' +
          '<div class="otp-chip"><span class="otp-swatch" style="background:' + tk.bgCanvas + '"></span><span class="otp-chip-hex">' + tk.bgCanvas + '</span></div>' +
          '<div class="otp-chip"><span class="otp-swatch" style="background:' + tk.bgSurface + '"></span><span class="otp-chip-hex">' + tk.bgSurface + '</span></div>' +
          '<div class="otp-chip"><span class="otp-swatch" style="background:' + tk.fgPrimary + '"></span><span class="otp-chip-hex">' + tk.fgPrimary + '</span></div>' +
          '<div class="otp-chip"><span class="otp-swatch" style="background:' + tk.accentPrimary + '"></span><span class="otp-chip-hex">' + tk.accentPrimary + '</span></div>' +
          '<div class="otp-chip"><span class="otp-swatch" style="background:' + tk.statusPositive + '"></span><span class="otp-chip-hex">' + tk.statusPositive + '</span></div>' +
        '</div>' +
      '</div>'
    );
  }

  function ensurePickerModal() {
    if (pickerState.modal) return pickerState.modal;
    if (typeof document === 'undefined' || !document.body) return null;

    var modal = document.getElementById('themePickerModal');
    if (!modal) {
      modal = document.createElement('div');
      modal.id = 'themePickerModal';
      document.body.appendChild(modal);
    }

    modal.setAttribute('role', 'dialog');
    modal.setAttribute('aria-modal', 'true');
    modal.setAttribute('aria-label', 'Select Omarchy theme');
    modal.hidden = true;

    modal.innerHTML =
      '<button type="button" class="otp-close-btn" aria-label="Close theme picker">' +
        '<svg width="18" height="18" viewBox="0 0 256 256" fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
          '<line x1="200" y1="56" x2="56" y2="200"/>' +
          '<line x1="200" y1="200" x2="56" y2="56"/>' +
        '</svg>' +
      '</button>' +
      '<div class="otp-deck-wrap">' +
        '<div class="otp-stage" role="listbox" aria-label="Omarchy theme deck"></div>' +
      '</div>' +
      '<div class="otp-controls">' +
        '<button type="button" class="otp-nav-btn" data-otp-dir="-1" aria-label="Previous theme">' +
          '<svg width="20" height="20" viewBox="0 0 256 256" fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
            '<polyline points="160 208 80 128 160 48"/>' +
          '</svg>' +
        '</button>' +
        '<button type="button" class="otp-title-btn" aria-label="Apply focused theme">' +
          '<span class="otp-title-text"></span>' +
          '<span class="otp-title-count"></span>' +
        '</button>' +
        '<button type="button" class="otp-nav-btn" data-otp-dir="1" aria-label="Next theme">' +
          '<svg width="20" height="20" viewBox="0 0 256 256" fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
            '<polyline points="96 48 176 128 96 208"/>' +
          '</svg>' +
        '</button>' +
      '</div>' +
      '<div class="otp-hint-bar" aria-hidden="true">' +
        '<span>← / → STEP</span>' +
        '<span>ENTER APPLY</span>' +
        '<span>T / ESC CLOSE</span>' +
      '</div>';

    var stage = modal.querySelector('.otp-stage');
    var titleBtn = modal.querySelector('.otp-title-btn');
    var closeBtn = modal.querySelector('.otp-close-btn');
    var prevBtn = modal.querySelector('[data-otp-dir="-1"]');
    var nextBtn = modal.querySelector('[data-otp-dir="1"]');

    modal.addEventListener('click', function (event) {
      if (event.target === modal) closePicker();
    });

    closeBtn.addEventListener('click', function () {
      closePicker();
    });

    prevBtn.addEventListener('click', function () {
      stepFocus(-1);
    });

    nextBtn.addEventListener('click', function () {
      stepFocus(1);
    });

    titleBtn.addEventListener('click', function () {
      chooseFocused();
    });

    stage.addEventListener('pointerdown', function (event) {
      if (event.pointerType !== 'touch') return;
      pickerState.swipeStartX = event.clientX;
      pickerState.swipeStartY = event.clientY;
    });

    stage.addEventListener('pointerup', function (event) {
      if (event.pointerType !== 'touch' || pickerState.swipeStartX === null) return;
      var dx = event.clientX - pickerState.swipeStartX;
      var dy = event.clientY - pickerState.swipeStartY;
      pickerState.swipeStartX = null;
      pickerState.swipeStartY = null;
      if (Math.abs(dx) > 44 && Math.abs(dx) > Math.abs(dy)) {
        pickerState.swallowClick = true;
        stepFocus(dx < 0 ? 1 : -1);
      }
    });

    stage.addEventListener(
      'click',
      function (event) {
        if (pickerState.swallowClick) {
          pickerState.swallowClick = false;
          event.stopPropagation();
          event.preventDefault();
        }
      },
      true
    );

    pickerState.modal = modal;
    pickerState.stage = stage;
    pickerState.titleText = modal.querySelector('.otp-title-text');
    pickerState.titleCount = modal.querySelector('.otp-title-count');
    return modal;
  }

  function renderDeck() {
    var stage = pickerState.stage;
    if (!stage) return;

    var center = pickerState.focusIndex;
    var total = THEMES.length;
    var activeTheme = THEMES[center];

    if (pickerState.titleText) {
      pickerState.titleText.textContent = activeTheme.name;
      pickerState.titleText.style.color = activeTheme.isLight
        ? activeTheme.tokens.bgCanvas
        : activeTheme.tokens.fgPrimary;
      pickerState.titleText.style.webkitTextStroke =
        '2px ' + (activeTheme.isLight ? activeTheme.tokens.fgPrimary : activeTheme.tokens.bgCanvas);
    }
    if (pickerState.titleCount) {
      pickerState.titleCount.textContent = (center + 1) + ' / ' + total;
    }

    stage.innerHTML = '';

    var visible = [];
    for (var idx = 0; idx < total; idx++) {
      var offset = wrapOffset(idx, center, total);
      var depth = Math.abs(offset);
      if (depth <= 2) {
        visible.push({ idx: idx, offset: offset, depth: depth, theme: THEMES[idx] });
      }
    }

    visible.sort(function (a, b) {
      return b.depth - a.depth;
    });

    for (var v = 0; v < visible.length; v++) {
      (function (item) {
        var btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'otp-card';
        btn.setAttribute('role', 'option');
        btn.setAttribute('aria-selected', item.depth === 0 ? 'true' : 'false');
        btn.setAttribute('aria-label', item.theme.name + (item.depth === 0 ? ' (press Enter to apply)' : ''));
        btn.dataset.theme = item.theme.id;
        btn.dataset.depth = String(item.depth);

        var shift = item.offset === 0 ? 0 : (item.offset > 0 ? 1 : -1) * (6 + item.depth * 12);
        var scale = item.depth === 0 ? 1 : 0.88;
        btn.style.transform = 'translateX(' + shift + '%) scale(' + scale + ')';
        btn.style.zIndex = String(10 - item.depth);
        btn.innerHTML = buildCardMarkup(item.theme);

        btn.addEventListener('click', function () {
          if (item.depth === 0) {
            chooseFocused();
          } else {
            pickerState.focusIndex = item.idx;
            renderDeck();
          }
        });

        stage.appendChild(btn);
      })(visible[v]);
    }
  }

  function stepFocus(delta) {
    var total = THEMES.length;
    var stageHadFocus =
      pickerState.stage &&
      typeof document !== 'undefined' &&
      pickerState.stage.contains(document.activeElement);
    pickerState.focusIndex = ((pickerState.focusIndex + delta) % total + total) % total;
    renderDeck();
    if (stageHadFocus && pickerState.stage) {
      var centerCard = pickerState.stage.querySelector('.otp-card[data-depth="0"]');
      if (centerCard && typeof centerCard.focus === 'function') {
        centerCard.focus({ preventScroll: true });
      }
    }
  }

  function closePickerImmediate() {
    if (!pickerState.isOpen) return;
    pickerState.isOpen = false;
    if (pickerState.modal) {
      pickerState.modal.classList.remove('is-open');
      pickerState.modal.hidden = true;
    }
    if (typeof document !== 'undefined') {
      document.documentElement.style.overflow = '';
    }
    var restore = pickerState.restoreFocus;
    pickerState.restoreFocus = null;
    if (restore && typeof restore.focus === 'function') {
      try {
        restore.focus({ preventScroll: true });
      } catch (e) {
        try {
          restore.focus();
        } catch (e2) {
          /* ignore */
        }
      }
    }
  }

  function chooseFocused() {
    var next = THEMES[pickerState.focusIndex];
    if (!next) return;
    switchTheme(
      next.id,
      function () {
        closePickerImmediate();
      },
      { frosted: true }
    );
  }

  function openPicker() {
    var modal = ensurePickerModal();
    if (!modal || pickerState.isOpen) return;

    pickerState.restoreFocus = document.activeElement;
    var activeId = document.documentElement.dataset.theme || readTheme();
    pickerState.focusIndex = indexOfTheme(activeId);
    pickerState.isOpen = true;

    modal.hidden = false;
    modal.classList.add('is-open');
    document.documentElement.style.overflow = 'hidden';
    renderDeck();

    var centerCard = modal.querySelector('.otp-card[data-depth="0"]');
    if (centerCard && typeof centerCard.focus === 'function') {
      centerCard.focus({ preventScroll: true });
    }
  }

  function closePicker() {
    closePickerImmediate();
  }

  function togglePicker() {
    if (pickerState.isOpen) {
      closePicker();
    } else {
      openPicker();
    }
  }

  function isTypingTarget(target) {
    if (!target || typeof target !== 'object') return false;
    var tag = target.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
    return Boolean(target.isContentEditable);
  }

  function onGlobalKeydown(event) {
    if (pickerState.isOpen) {
      if (event.key === 'Tab') {
        var modal = pickerState.modal;
        if (!modal) return;
        var candidates = modal.querySelectorAll(
          'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
        );
        var focusables = [];
        for (var i = 0; i < candidates.length; i++) {
          if (candidates[i].getClientRects().length > 0) focusables.push(candidates[i]);
        }
        if (!focusables.length) return;
        var first = focusables[0];
        var last = focusables[focusables.length - 1];
        var active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !modal.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !modal.contains(active)) {
          event.preventDefault();
          first.focus();
        }
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        closePicker();
        return;
      }
      if (event.key === 'ArrowLeft' || event.key === 'Left') {
        event.preventDefault();
        stepFocus(-1);
        return;
      }
      if (event.key === 'ArrowRight' || event.key === 'Right') {
        event.preventDefault();
        stepFocus(1);
        return;
      }
      if (event.key === 'Enter') {
        var tgt = event.target;
        if (
          tgt &&
          typeof tgt.matches === 'function' &&
          tgt.matches('button.otp-nav-btn, button.otp-close-btn')
        ) {
          return;
        }
        event.preventDefault();
        chooseFocused();
        return;
      }
      if ((event.key === 't' || event.key === 'T') && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault();
        closePicker();
        return;
      }
      return;
    }

    if (isTypingTarget(event.target)) return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.key === 't' || event.key === 'T') {
      event.preventDefault();
      openPicker();
    }
  }

  /* ========================================================================
     Inline Theme Strip
     ======================================================================== */

  var stripContainers = [];

  function syncInlineStrips(activeId) {
    for (var s = 0; s < stripContainers.length; s++) {
      var el = stripContainers[s];
      if (!el || !el.isConnected) continue;
      var buttons = el.querySelectorAll('[data-theme-id]');
      for (var b = 0; b < buttons.length; b++) {
        var btn = buttons[b];
        var selected = btn.getAttribute('data-theme-id') === activeId;
        btn.setAttribute('aria-pressed', selected ? 'true' : 'false');
      }
    }
  }

  function renderInlineThemeStrip(container) {
    if (typeof document === 'undefined') return null;
    var el = typeof container === 'string' ? document.querySelector(container) : container;
    if (!el) return null;

    var activeId = document.documentElement.dataset.theme || readTheme();
    el.classList.add('omamic-theme-strip');
    el.innerHTML = '';

    for (var j = 0; j < THEMES.length; j++) {
      (function (theme, idx) {
        if (idx > 0) {
          var sep = document.createElement('span');
          sep.className = 'omamic-theme-strip-sep';
          sep.setAttribute('aria-hidden', 'true');
          sep.textContent = '/';
          el.appendChild(sep);
        }
        var btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'omamic-theme-strip-btn';
        btn.setAttribute('data-theme-id', theme.id);
        btn.setAttribute('aria-pressed', theme.id === activeId ? 'true' : 'false');
        btn.textContent = theme.name;
        btn.addEventListener('click', function () {
          switchTheme(theme.id);
        });
        el.appendChild(btn);
      })(THEMES[j], j);
    }

    if (stripContainers.indexOf(el) === -1) {
      stripContainers.push(el);
    }
    return el;
  }

  if (typeof document !== 'undefined') {
    document.addEventListener('keydown', onGlobalKeydown);
    global.addEventListener(THEME_EVENT, function (event) {
      var id = event && event.detail && event.detail.id ? event.detail.id : readTheme();
      syncInlineStrips(id);
    });

    var initialId = readTheme();
    document.documentElement.dataset.theme = initialId;
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', function () {
        applyTheme(readTheme());
      });
    } else {
      applyTheme(initialId);
    }
  }

  global.OmamicThemes = {
    THEMES: THEMES,
    THEME_KEY: THEME_KEY,
    DEFAULT_THEME: DEFAULT_THEME,
    THEME_EVENT: THEME_EVENT,
    getTheme: getTheme,
    readTheme: readTheme,
    applyTheme: applyTheme,
    switchTheme: switchTheme,
    stepTheme: stepTheme,
    openPicker: openPicker,
    closePicker: closePicker,
    togglePicker: togglePicker,
    renderInlineThemeStrip: renderInlineThemeStrip,
  };
})(typeof window !== 'undefined' ? window : globalThis);
