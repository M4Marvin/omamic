import bpy from 'bpy';
import { Vector } from 'mathutils';
import { world_to_camera_view } from 'bpy_extras.object_utils';

export const PHONE_ASPECT = 1080 / 2392; // 0.45150501672240805
export const MONITOR_ASPECT = 16 / 9;

export const DIMENSIONS = {
  // Phone (portrait local space: X width, Y thickness, Z height; front screen faces -Y)
  phoneScreenW: 0.06800,
  phoneScreenH: 0.06800 * (2392 / 1080), // 0.1506074074 m
  phoneBezel: 0.0022,
  phoneDepth: 0.0078,
  phoneCornerR: 0.0046,
  phoneScreenCornerR: 0.0030,

  // Monitor (local space: X width, Y thickness, Z height; front screen faces -Y)
  monitorScreenW: 0.5280,
  monitorScreenH: 0.5280 * (9 / 16), // 0.2970 m
  monitorBezel: 0.0060,
  monitorDepth: 0.0160,

  // Keyboard (75% mechanical, 16u x 6u)
  keyUnit: 0.01905,
  keyGap: 0.0015,
  kbBezelX: 0.0085,
  kbBezelY: 0.0090,
  kbCaseFrontZ: 0.0155,
  kbCaseBackZ: 0.0245,

  // Cable
  cableRadius: 0.0018,
};

export const PALETTE = {
  osakaJadeBg: '#111C18',
  slateDesk: '#151E1B',
  slateDeskAlt: '#111916',
  screenGlass: '#0B1310',
  bezelGlass: '#070C0A',
  graphiteCase: '#1D2321',
  plateDark: '#0E1311',
  keyAlpha: '#202623',
  keyMod: '#141917',
  keyJade: '#345747',
  mouseMatte: '#1A201D',
  titaniumRail: '#4A5350',
  anodizedStand: '#1F2523',
  darkMetal: '#383F3C',
  cableDark: '#161B19',
  cableWeaveLight: '#28312D',
};

export function srgbChannelToLinear(c) {
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

export function srgbToLinear(hexOrRgb, alpha = 1.0) {
  let r, g, b;
  if (typeof hexOrRgb === 'string') {
    const clean = hexOrRgb.replace('#', '');
    r = parseInt(clean.slice(0, 2), 16) / 255;
    g = parseInt(clean.slice(2, 4), 16) / 255;
    b = parseInt(clean.slice(4, 6), 16) / 255;
  } else {
    [r, g, b] = hexOrRgb;
    if (r > 1 || g > 1 || b > 1) {
      r /= 255;
      g /= 255;
      b /= 255;
    }
  }
  return [
    srgbChannelToLinear(r),
    srgbChannelToLinear(g),
    srgbChannelToLinear(b),
    alpha,
  ];
}

function getOrCreateCollection(name, parent = C.scene.collection) {
  let col = D.collections.get(name);
  if (!col) {
    col = D.collections.new(name);
    parent.children.link(col);
  }
  return col;
}

function linkToCollection(ob, col) {
  for (const c of Array.from(ob.users_collection)) {
    c.objects.unlink(ob);
  }
  col.objects.link(ob);
}

function assignMaterial(ob, mat) {
  if (ob.data.materials.length === 0) {
    ob.data.materials.append(mat);
  } else {
    ob.data.materials[0] = mat;
  }
}

function makePrincipledMaterial(name, opts) {
  const mat = D.materials.new(name);
  mat.use_nodes = true;
  const nt = mat.node_tree;
  const bsdf = nt.nodes.get('Principled BSDF');
  if (opts.color) {
    bsdf.inputs.get('Base Color').default_value = srgbToLinear(opts.color);
  }
  if (opts.metallic !== undefined) {
    bsdf.inputs.get('Metallic').default_value = opts.metallic;
  }
  if (opts.roughness !== undefined) {
    bsdf.inputs.get('Roughness').default_value = opts.roughness;
  }
  if (opts.specular !== undefined) {
    bsdf.inputs.get('Specular IOR Level').default_value = opts.specular;
  }
  if (opts.emissionColor) {
    bsdf.inputs.get('Emission Color').default_value = srgbToLinear(opts.emissionColor);
    bsdf.inputs.get('Emission Strength').default_value = opts.emissionStrength ?? 0.0;
  }
  if (opts.coatWeight !== undefined) {
    bsdf.inputs.get('Coat Weight').default_value = opts.coatWeight;
    bsdf.inputs.get('Coat Roughness').default_value = opts.coatRoughness ?? 0.25;
  }
  return mat;
}

function createMaterials() {
  const mats = {};

  // 1. Matte architectural slate desk surface (roughness ~0.78, micro-grain bump)
  {
    const mat = makePrincipledMaterial('Mat_SlateDesk', {
      color: PALETTE.slateDesk,
      metallic: 0.0,
      roughness: 0.80,
      specular: 0.20,
    });
    const nt = mat.node_tree;
    const bsdf = nt.nodes.get('Principled BSDF');

    const texCoord = nt.nodes.new('ShaderNodeTexCoord');
    const macroNoise = nt.nodes.new('ShaderNodeTexNoise');
    macroNoise.inputs.get('Scale').default_value = 3.8;
    macroNoise.inputs.get('Detail').default_value = 6.0;
    macroNoise.inputs.get('Roughness').default_value = 0.65;
    nt.links.new(texCoord.outputs.get('Object'), macroNoise.inputs.get('Vector'));

    const colorMix = nt.nodes.new('ShaderNodeMix');
    colorMix.data_type = 'RGBA';
    colorMix.inputs.get('A').default_value = srgbToLinear(PALETTE.slateDeskAlt);
    colorMix.inputs.get('B').default_value = srgbToLinear(PALETTE.slateDesk);
    nt.links.new(macroNoise.outputs.get('Fac'), colorMix.inputs.get('Factor'));
    nt.links.new(colorMix.outputs.get('Result'), bsdf.inputs.get('Base Color'));

    const roughMap = nt.nodes.new('ShaderNodeMapRange');
    roughMap.inputs.get('From Min').default_value = 0.2;
    roughMap.inputs.get('From Max').default_value = 0.8;
    roughMap.inputs.get('To Min').default_value = 0.73;
    roughMap.inputs.get('To Max').default_value = 0.83;
    nt.links.new(macroNoise.outputs.get('Fac'), roughMap.inputs.get('Value'));
    nt.links.new(roughMap.outputs.get('Result'), bsdf.inputs.get('Roughness'));

    const microNoise = nt.nodes.new('ShaderNodeTexNoise');
    microNoise.inputs.get('Scale').default_value = 260.0;
    microNoise.inputs.get('Detail').default_value = 8.0;
    microNoise.inputs.get('Roughness').default_value = 0.7;
    nt.links.new(texCoord.outputs.get('Object'), microNoise.inputs.get('Vector'));

    const bump = nt.nodes.new('ShaderNodeBump');
    bump.inputs.get('Strength').default_value = 0.14;
    bump.inputs.get('Distance').default_value = 0.00018;
    nt.links.new(microNoise.outputs.get('Fac'), bump.inputs.get('Height'));
    nt.links.new(bump.outputs.get('Normal'), bsdf.inputs.get('Normal'));

    mats.slateDesk = mat;
  }

  // 2. Seamless dark architectural studio backdrop
  mats.backdrop = makePrincipledMaterial('Mat_Backdrop', {
    color: PALETTE.osakaJadeBg,
    metallic: 0.0,
    roughness: 0.92,
    specular: 0.10,
  });

  // 3. Dark matte anti-reflective screen glass (#0B1310)
  mats.screenGlass = makePrincipledMaterial('Mat_ScreenGlass', {
    color: PALETTE.screenGlass,
    metallic: 0.0,
    roughness: 0.58,
    specular: 0.08,
    emissionColor: PALETTE.screenGlass,
    emissionStrength: 0.22,
  });

  // 4. Phone front bezel glass
  mats.bezelGlass = makePrincipledMaterial('Mat_BezelGlass', {
    color: PALETTE.bezelGlass,
    metallic: 0.0,
    roughness: 0.14,
    specular: 0.45,
  });

  // 5. CNC Anodized dark-graphite case (keyboard & monitor chassis)
  {
    const mat = makePrincipledMaterial('Mat_GraphiteCase', {
      color: PALETTE.graphiteCase,
      metallic: 0.88,
      roughness: 0.34,
      specular: 0.5,
    });
    const nt = mat.node_tree;
    const bsdf = nt.nodes.get('Principled BSDF');
    const tc = nt.nodes.new('ShaderNodeTexCoord');
    const noise = nt.nodes.new('ShaderNodeTexNoise');
    noise.inputs.get('Scale').default_value = 320.0;
    noise.inputs.get('Detail').default_value = 4.0;
    nt.links.new(tc.outputs.get('Object'), noise.inputs.get('Vector'));
    const bump = nt.nodes.new('ShaderNodeBump');
    bump.inputs.get('Strength').default_value = 0.04;
    bump.inputs.get('Distance').default_value = 0.00008;
    nt.links.new(noise.outputs.get('Fac'), bump.inputs.get('Height'));
    nt.links.new(bump.outputs.get('Normal'), bsdf.inputs.get('Normal'));
    mats.graphiteCase = mat;
  }

  // 6. Keyboard recessed switch plate
  mats.plateDark = makePrincipledMaterial('Mat_PlateDark', {
    color: PALETTE.plateDark,
    metallic: 0.4,
    roughness: 0.72,
    specular: 0.2,
  });

  // 7. Keycaps: alpha, modifier, muted matte-jade Esc (#345747)
  const addPbtMicroTexture = (mat) => {
    const nt = mat.node_tree;
    const bsdf = nt.nodes.get('Principled BSDF');
    const tc = nt.nodes.new('ShaderNodeTexCoord');
    const noise = nt.nodes.new('ShaderNodeTexNoise');
    noise.inputs.get('Scale').default_value = 420.0;
    noise.inputs.get('Detail').default_value = 5.0;
    nt.links.new(tc.outputs.get('Object'), noise.inputs.get('Vector'));
    const bump = nt.nodes.new('ShaderNodeBump');
    bump.inputs.get('Strength').default_value = 0.06;
    bump.inputs.get('Distance').default_value = 0.00008;
    nt.links.new(noise.outputs.get('Fac'), bump.inputs.get('Height'));
    nt.links.new(bump.outputs.get('Normal'), bsdf.inputs.get('Normal'));
  };

  mats.keyAlpha = makePrincipledMaterial('Mat_KeyAlpha', {
    color: PALETTE.keyAlpha,
    metallic: 0.0,
    roughness: 0.66,
    specular: 0.32,
  });
  addPbtMicroTexture(mats.keyAlpha);

  mats.keyMod = makePrincipledMaterial('Mat_KeyMod', {
    color: PALETTE.keyMod,
    metallic: 0.0,
    roughness: 0.68,
    specular: 0.30,
  });
  addPbtMicroTexture(mats.keyMod);

  mats.keyJade = makePrincipledMaterial('Mat_KeyJade', {
    color: PALETTE.keyJade,
    metallic: 0.0,
    roughness: 0.62,
    specular: 0.35,
  });
  addPbtMicroTexture(mats.keyJade);

  // 8. Mouse matte & metal wheel
  mats.mouseMatte = makePrincipledMaterial('Mat_MouseMatte', {
    color: PALETTE.mouseMatte,
    metallic: 0.0,
    roughness: 0.62,
    specular: 0.32,
  });

  mats.darkMetal = makePrincipledMaterial('Mat_DarkMetal', {
    color: PALETTE.darkMetal,
    metallic: 0.90,
    roughness: 0.25,
    specular: 0.55,
  });

  // 9. Titanium phone rails (metallic 0.85, roughness 0.28)
  mats.titaniumRail = makePrincipledMaterial('Mat_TitaniumRail', {
    color: PALETTE.titaniumRail,
    metallic: 0.85,
    roughness: 0.28,
    specular: 0.55,
  });

  // 10. Machined dark-anodized aluminum desk stand
  mats.anodizedStand = makePrincipledMaterial('Mat_AnodizedStand', {
    color: PALETTE.anodizedStand,
    metallic: 0.86,
    roughness: 0.31,
    specular: 0.5,
  });

  // 11. Matte dark braided IEM cable (procedural diagonal weave bump)
  {
    const mat = makePrincipledMaterial('Mat_BraidedCable', {
      color: PALETTE.cableDark,
      metallic: 0.0,
      roughness: 0.76,
      specular: 0.25,
    });
    const nt = mat.node_tree;
    const bsdf = nt.nodes.get('Principled BSDF');

    const tc = nt.nodes.new('ShaderNodeTexCoord');
    const mapping = nt.nodes.new('ShaderNodeMapping');
    mapping.inputs.get('Scale').default_value = [1.0, 1.0, 1.0];
    nt.links.new(tc.outputs.get('UV'), mapping.inputs.get('Vector'));

    const wave1 = nt.nodes.new('ShaderNodeTexWave');
    wave1.wave_type = 'BANDS';
    wave1.bands_direction = 'DIAGONAL';
    wave1.wave_profile = 'SIN';
    wave1.inputs.get('Scale').default_value = 38.0;
    wave1.inputs.get('Distortion').default_value = 0.5;
    wave1.inputs.get('Detail').default_value = 2.0;
    nt.links.new(mapping.outputs.get('Vector'), wave1.inputs.get('Vector'));

    const mapping2 = nt.nodes.new('ShaderNodeMapping');
    mapping2.inputs.get('Scale').default_value = [-1.0, 1.0, 1.0];
    nt.links.new(tc.outputs.get('UV'), mapping2.inputs.get('Vector'));

    const wave2 = nt.nodes.new('ShaderNodeTexWave');
    wave2.wave_type = 'BANDS';
    wave2.bands_direction = 'DIAGONAL';
    wave2.wave_profile = 'SIN';
    wave2.inputs.get('Scale').default_value = 38.0;
    wave2.inputs.get('Distortion').default_value = 0.5;
    wave2.inputs.get('Detail').default_value = 2.0;
    nt.links.new(mapping2.outputs.get('Vector'), wave2.inputs.get('Vector'));

    const maxNode = nt.nodes.new('ShaderNodeMath');
    maxNode.operation = 'MAXIMUM';
    nt.links.new(wave1.outputs.get('Fac'), maxNode.inputs[0]);
    nt.links.new(wave2.outputs.get('Fac'), maxNode.inputs[1]);

    const colorMix = nt.nodes.new('ShaderNodeMix');
    colorMix.data_type = 'RGBA';
    colorMix.inputs.get('A').default_value = srgbToLinear(PALETTE.cableDark);
    colorMix.inputs.get('B').default_value = srgbToLinear(PALETTE.cableWeaveLight);
    nt.links.new(maxNode.outputs.get('Value'), colorMix.inputs.get('Factor'));
    nt.links.new(colorMix.outputs.get('Result'), bsdf.inputs.get('Base Color'));

    const bump = nt.nodes.new('ShaderNodeBump');
    bump.inputs.get('Strength').default_value = 0.42;
    bump.inputs.get('Distance').default_value = 0.00024;
    nt.links.new(maxNode.outputs.get('Value'), bump.inputs.get('Height'));
    nt.links.new(bump.outputs.get('Normal'), bsdf.inputs.get('Normal'));

    mats.braidedCable = mat;
  }

  return mats;
}

// ---------- Geometry Helpers ----------

function roundedRectPoints(hw, hh, r, segsPerCorner = 6) {
  const cr = Math.min(r, hw * 0.99, hh * 0.99);
  if (cr <= 1e-6) {
    return [
      [-hw, -hh],
      [hw, -hh],
      [hw, hh],
      [-hw, hh],
    ];
  }
  const corners = [
    { cx: hw - cr, cy: -hh + cr, start: -Math.PI / 2, end: 0 },
    { cx: hw - cr, cy: hh - cr, start: 0, end: Math.PI / 2 },
    { cx: -hw + cr, cy: hh - cr, start: Math.PI / 2, end: Math.PI },
    { cx: -hw + cr, cy: -hh + cr, start: Math.PI, end: (3 * Math.PI) / 2 },
  ];
  const pts = [];
  for (const c of corners) {
    for (let i = 0; i <= segsPerCorner; i++) {
      const a = c.start + ((c.end - c.start) * i) / segsPerCorner;
      pts.push([c.cx + cr * Math.cos(a), c.cy + cr * Math.sin(a)]);
    }
  }
  return pts;
}

function buildRoundedLoopArrays(pts2d, halfDepth, chamfer = 0.0008, axis = 'Z') {
  // Builds a watertight extruded slab with chamfered front/back lips.
  // axis = 'Z': pts2d in (X, Y), extruded along Z in [-halfDepth, +halfDepth]
  // axis = 'Y': pts2d in (X, Z), extruded along Y in [-halfDepth, +halfDepth]
  const n = pts2d.length;
  const ch = Math.min(chamfer, halfDepth * 0.45);
  // Compute inward normal for each vertex in 2D
  const inward = pts2d.map((p, i) => {
    const prev = pts2d[(i - 1 + n) % n];
    const next = pts2d[(i + 1) % n];
    const dx1 = p[0] - prev[0];
    const dy1 = p[1] - prev[1];
    const l1 = Math.hypot(dx1, dy1) || 1;
    const dx2 = next[0] - p[0];
    const dy2 = next[1] - p[1];
    const l2 = Math.hypot(dx2, dy2) || 1;
    // CCW loop -> inward normal is (-dy, dx)
    const nx = (-dy1 / l1 + -dy2 / l2) * 0.5;
    const ny = (dx1 / l1 + dx2 / l2) * 0.5;
    const nl = Math.hypot(nx, ny) || 1;
    return [nx / nl, ny / nl];
  });

  const makeRing = (inset, zVal) => {
    return pts2d.map((p, i) => {
      const u = p[0] + inward[i][0] * inset;
      const v = p[1] + inward[i][1] * inset;
      return axis === 'Z' ? [u, v, zVal] : [u, zVal, v];
    });
  };

  let rings;
  if (ch > 1e-6) {
    rings = [
      makeRing(ch, -halfDepth),
      makeRing(0, -halfDepth + ch),
      makeRing(0, halfDepth - ch),
      makeRing(ch, halfDepth),
    ];
  } else {
    rings = [makeRing(0, -halfDepth), makeRing(0, halfDepth)];
  }

  const positions = [];
  for (const ring of rings) {
    for (const v of ring) positions.push(v[0], v[1], v[2]);
  }

  const faceVerts = [];
  const faceSizes = [];

  // Bottom cap (reversed winding for outward normal)
  for (let i = n - 1; i >= 0; i--) faceVerts.push(i);
  faceSizes.push(n);

  // Side quads between adjacent rings
  for (let r = 0; r < rings.length - 1; r++) {
    const base0 = r * n;
    const base1 = (r + 1) * n;
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      if (axis === 'Z') {
        faceVerts.push(base0 + i, base0 + j, base1 + j, base1 + i);
      } else {
        faceVerts.push(base0 + i, base1 + i, base1 + j, base0 + j);
      }
      faceSizes.push(4);
    }
  }

  // Top cap
  const topBase = (rings.length - 1) * n;
  for (let i = 0; i < n; i++) faceVerts.push(topBase + i);
  faceSizes.push(n);

  return {
    positions: new Float32Array(positions),
    faceVertices: new Int32Array(faceVerts),
    faceSizes: new Int32Array(faceSizes),
  };
}

async function createMeshObject(name, arrays, mat, col, smooth = false) {
  const mesh = D.meshes.new(name);
  const ob = D.objects.new(name, mesh);
  col.objects.link(ob);
  await bulk.mesh_upload({
    object: ob.name,
    positions: arrays.positions,
    face_vertices: arrays.faceVertices,
    face_sizes: arrays.faceSizes,
    uvs: arrays.uvs,
  });
  if (smooth) {
    ob.data.shade_smooth();
  }
  if (mat) assignMaterial(ob, mat);
  return ob;
}

async function createBeveledBox(name, sx, sy, sz, bevel, mat, col, segments = 3) {
  const pts = roundedRectPoints(sx / 2, sy / 2, Math.max(bevel * 1.4, 0.0005), 4);
  const arrays = buildRoundedLoopArrays(pts, sz / 2, bevel, 'Z');
  const ob = await createMeshObject(name, arrays, mat, col, segments > 1);
  return ob;
}

// Create planar screen quad strictly in XZ plane facing -Y
async function createScreenQuad(name, width, height, mat, col) {
  const hw = width / 2;
  const hh = height / 2;
  const positions = new Float32Array([
    -hw, 0, -hh, // bottom-left
     hw, 0, -hh, // bottom-right
     hw, 0,  hh, // top-right
    -hw, 0,  hh, // top-left
  ]);
  const faceVertices = new Int32Array([0, 1, 2, 3]);
  const faceSizes = new Int32Array([4]);
  const uvs = new Float32Array([0, 0, 1, 0, 1, 1, 0, 1]);
  return await createMeshObject(
    name,
    { positions, faceVertices, faceSizes, uvs },
    mat,
    col,
    false
  );
}

// Create a rounded rectangular frame (bezel) in XZ plane with inner rounded aperture
function buildBezelFrameArrays(outerW, outerH, outerR, innerW, innerH, innerR, thickness, segs = 8) {
  const outerPts = roundedRectPoints(outerW / 2, outerH / 2, outerR, segs);
  const innerPts = roundedRectPoints(innerW / 2, innerH / 2, innerR, segs);
  const n = outerPts.length; // equal length because same segsPerCorner
  const positions = [];
  // 4 rings: front outer (y = -thickness), front inner (y = -thickness), back inner (y = 0), back outer (y = 0)
  for (const [x, z] of outerPts) positions.push(x, -thickness, z);
  for (const [x, z] of innerPts) positions.push(x, -thickness, z);
  for (const [x, z] of innerPts) positions.push(x, 0, z);
  for (const [x, z] of outerPts) positions.push(x, 0, z);

  const faceVerts = [];
  const faceSizes = [];
  const addQuadRing = (a0, a1, flip = false) => {
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      if (flip) {
        faceVerts.push(a0 + i, a1 + i, a1 + j, a0 + j);
      } else {
        faceVerts.push(a0 + i, a0 + j, a1 + j, a1 + i);
      }
      faceSizes.push(4);
    }
  };
  addQuadRing(0, n, true);       // front face
  addQuadRing(n, 2 * n, true);   // inner lip
  addQuadRing(2 * n, 3 * n, true); // back face
  addQuadRing(3 * n, 0, true);   // outer edge

  return {
    positions: new Float32Array(positions),
    faceVertices: new Int32Array(faceVerts),
    faceSizes: new Int32Array(faceSizes),
  };
}

// ---------- Prop Builders ----------

async function buildDeskAndBackdrop(mats, col) {
  // Desk surface: top exactly at Z = 0.0 (flat shaded so large top N-gon has zero diagonal normal crease!)
  const desk = await createBeveledBox(
    'DeskSurface',
    2.80,
    1.50,
    0.032,
    0.0020,
    mats.slateDesk,
    col,
    1
  );
  desk.location = [0, 0.12, -0.016];

  // Seamless curved architectural backdrop behind desk
  const segs = 24;
  const width = 4.2;
  const hw = width / 2;
  const profile = [];
  // Floor extension behind desk, smooth cove curve, tall vertical architectural wall
  const yStart = 0.78;
  const zFloor = -0.05;
  const radius = 0.24;
  profile.push([yStart, zFloor]);
  for (let i = 0; i <= segs; i++) {
    const a = -Math.PI / 2 + (Math.PI / 2) * (i / segs);
    const y = yStart + 0.15 + radius * Math.cos(a);
    const z = zFloor + radius + radius * Math.sin(a);
    profile.push([y, z]);
  }
  profile.push([yStart + 0.15 + radius, 1.85]);

  const positions = [];
  const faceVerts = [];
  const faceSizes = [];
  for (const [y, z] of profile) {
    positions.push(-hw, y, z);
    positions.push(hw, y, z);
  }
  for (let i = 0; i < profile.length - 1; i++) {
    const a = i * 2;
    const b = (i + 1) * 2;
    faceVerts.push(a, a + 1, b + 1, b);
    faceSizes.push(4);
  }

  const backdrop = await createMeshObject(
    'StudioBackdrop',
    {
      positions: new Float32Array(positions),
      faceVertices: new Int32Array(faceVerts),
      faceSizes: new Int32Array(faceSizes),
    },
    mats.backdrop,
    col,
    true
  );

  return { desk, backdrop };
}

async function buildMonitor(mats, col) {
  const root = D.objects.new('MonitorGroup', null);
  col.objects.link(root);

  const sw = DIMENSIONS.monitorScreenW;
  const sh = DIMENSIONS.monitorScreenH;
  const bz = DIMENSIONS.monitorBezel;
  const outerW = sw + bz * 2;
  const outerH = sh + bz * 2;
  const depth = DIMENSIONS.monitorDepth;

  // Screen plane centered at local (0, 0, 0), facing -Y
  const screen = await createScreenQuad('MonitorScreen', sw, sh, mats.screenGlass, col);
  screen.parent = root;
  screen.location = [0, 0, 0];

  // Bezel lip (0.5 mm proud of screen around perimeter, rounded outer corners)
  const bezelArrays = buildBezelFrameArrays(
    outerW,
    outerH,
    0.005,
    sw,
    sh,
    0.0008,
    0.0006,
    6
  );
  const bezel = await createMeshObject('MonitorBezel', bezelArrays, mats.graphiteCase, col, false);
  bezel.parent = root;
  bezel.location = [0, 0, 0];

  // Main rear chassis behind y = 0
  const bodyPts = roundedRectPoints(outerW / 2, outerH / 2, 0.005, 6);
  const bodyArrays = buildRoundedLoopArrays(bodyPts, depth / 2, 0.0022, 'Y');
  const body = await createMeshObject('MonitorBody', bodyArrays, mats.graphiteCase, col, false);
  body.parent = root;
  body.location = [0, depth / 2 + 0.0002, 0];

  // Machined matte L-stand (foot rests at local z = -elevZ so we position MonitorGroup at desired screen center Z)
  const elevZ = sh / 2 + bz + 0.068; // 68 mm clearance below bezel to desk Z=0
  const standBase = await createBeveledBox(
    'MonitorStandBase',
    0.220,
    0.160,
    0.007,
    0.0014,
    mats.anodizedStand,
    col
  );
  standBase.parent = root;
  standBase.location = [0, 0.055, -elevZ + 0.0035];

  const colHeight = elevZ + 0.015;
  const standCol = await createBeveledBox(
    'MonitorStandColumn',
    0.046,
    0.016,
    colHeight,
    0.0014,
    mats.anodizedStand,
    col
  );
  standCol.parent = root;
  standCol.location = [0, 0.090, -elevZ + colHeight / 2 + 0.004];

  const standNeck = await createBeveledBox(
    'MonitorStandNeck',
    0.044,
    0.074,
    0.024,
    0.0012,
    mats.anodizedStand,
    col
  );
  standNeck.parent = root;
  standNeck.location = [0, 0.052, 0.0];

  return { root, screen, bezel, body, standBase, standCol, standNeck, elevZ };
}

function get75PercentLayout() {
  // 6 rows, bottom (row 0) to top (row 5), each exactly 16.0u wide
  return [
    // Row 0 (bottom)
    [
      { w: 1.25, role: 'mod' },
      { w: 1.25, role: 'mod' },
      { w: 1.25, role: 'mod' },
      { w: 6.25, role: 'alpha' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
    // Row 1 (ZXCV)
    [
      { w: 2.25, role: 'mod' },
      ...Array.from({ length: 7 }, () => ({ w: 1.0, role: 'alpha' })),
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.75, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
    // Row 2 (ASDF)
    [
      { w: 1.75, role: 'mod' },
      ...Array.from({ length: 11 }, () => ({ w: 1.0, role: 'alpha' })),
      { w: 2.25, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
    // Row 3 (QWERTY)
    [
      { w: 1.5, role: 'mod' },
      ...Array.from({ length: 12 }, () => ({ w: 1.0, role: 'alpha' })),
      { w: 1.5, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
    // Row 4 (Numbers)
    [
      { w: 1.0, role: 'mod' },
      ...Array.from({ length: 12 }, () => ({ w: 1.0, role: 'alpha' })),
      { w: 2.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
    // Row 5 (Function row)
    [
      { w: 1.0, role: 'jade' }, // Esc
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'alpha' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
      { w: 1.0, role: 'mod' },
    ],
  ];
}

function appendSculptedKeycap(buf, cx, cy, zBase, w, d, h) {
  // Sculpted trapezoidal keycap with chamfered top face
  const bw = w / 2;
  const bd = d / 2;
  const mw = Math.max(bw - 0.0020, 0.002);
  const md = Math.max(bd - 0.0022, 0.002);
  const tw = Math.max(mw - 0.0007, 0.0015);
  const td = Math.max(md - 0.0007, 0.0015);
  const yShift = 0.0005; // slightly shifted back for authentic keycap sculpture

  const baseIdx = buf.positions.length / 3;
  const verts = [
    // Bottom ring (zBase)
    [cx - bw, cy - bd, zBase],
    [cx + bw, cy - bd, zBase],
    [cx + bw, cy + bd, zBase],
    [cx - bw, cy + bd, zBase],
    // Upper shoulder ring (zBase + h - 0.0010)
    [cx - mw, cy - md + yShift, zBase + h - 0.0010],
    [cx + mw, cy - md + yShift, zBase + h - 0.0010],
    [cx + mw, cy + md + yShift, zBase + h - 0.0010],
    [cx - mw, cy + md + yShift, zBase + h - 0.0010],
    // Top chamfer ring (zBase + h)
    [cx - tw, cy - td + yShift, zBase + h],
    [cx + tw, cy - td + yShift, zBase + h],
    [cx + tw, cy + td + yShift, zBase + h],
    [cx - tw, cy + td + yShift, zBase + h],
  ];
  for (const v of verts) buf.positions.push(v[0], v[1], v[2]);

  const addQuad = (a, b, c, dIdx) => {
    buf.faceVertices.push(baseIdx + a, baseIdx + b, baseIdx + c, baseIdx + dIdx);
    buf.faceSizes.push(4);
  };
  // Bottom
  addQuad(3, 2, 1, 0);
  // Side skirts (ring 0 -> 1)
  for (let i = 0; i < 4; i++) {
    const j = (i + 1) % 4;
    addQuad(i, j, 4 + j, 4 + i);
  }
  // Top bevel (ring 1 -> 2)
  for (let i = 0; i < 4; i++) {
    const j = (i + 1) % 4;
    addQuad(4 + i, 4 + j, 8 + j, 8 + i);
  }
  // Top dish face
  addQuad(8, 9, 10, 11);
}

async function buildKeyboard(mats, col) {
  const root = D.objects.new('KeyboardGroup', null);
  col.objects.link(root);

  const u = DIMENSIONS.keyUnit;
  const gap = DIMENSIONS.keyGap;
  const keyAreaW = 16 * u;
  const keyAreaD = 6 * u;
  const caseW = keyAreaW + DIMENSIONS.kbBezelX * 2;
  const caseD = keyAreaD + DIMENSIONS.kbBezelY * 2;

  // Wedge aluminum case (4 deg typing slope)
  const hw = caseW / 2;
  const hd = caseD / 2;
  const zFront = DIMENSIONS.kbCaseFrontZ;
  const zBack = DIMENSIONS.kbCaseBackZ;
  const casePts = roundedRectPoints(hw, hd, 0.0045, 5);
  const n = casePts.length;
  const ch = 0.0014;
  // Build wedge case with beveled top lip
  const casePos = [];
  const zAt = (y, insetZ = 0) => {
    const t = (y + hd) / caseD;
    return (zFront + (zBack - zFront) * t) - insetZ;
  };
  const inward = casePts.map((p, i) => {
    const prev = casePts[(i - 1 + n) % n];
    const next = casePts[(i + 1) % n];
    const dx1 = p[0] - prev[0], dy1 = p[1] - prev[1], l1 = Math.hypot(dx1, dy1) || 1;
    const dx2 = next[0] - p[0], dy2 = next[1] - p[1], l2 = Math.hypot(dx2, dy2) || 1;
    const nx = (-dy1 / l1 - dy2 / l2) * 0.5;
    const ny = (dx1 / l1 + dx2 / l2) * 0.5;
    const nl = Math.hypot(nx, ny) || 1;
    return [nx / nl, ny / nl];
  });
  // Ring 0: bottom inset
  for (let i = 0; i < n; i++) {
    casePos.push(casePts[i][0] + inward[i][0] * 0.001, casePts[i][1] + inward[i][1] * 0.001, 0.0);
  }
  // Ring 1: lower wall
  for (let i = 0; i < n; i++) {
    casePos.push(casePts[i][0], casePts[i][1], 0.0012);
  }
  // Ring 2: top outer lip
  for (let i = 0; i < n; i++) {
    casePos.push(casePts[i][0], casePts[i][1], zAt(casePts[i][1], ch));
  }
  // Ring 3: top chamfer inner
  for (let i = 0; i < n; i++) {
    const x = casePts[i][0] + inward[i][0] * ch;
    const y = casePts[i][1] + inward[i][1] * ch;
    casePos.push(x, y, zAt(y, 0));
  }
  const caseFV = [];
  const caseFS = [];
  for (let i = n - 1; i >= 0; i--) caseFV.push(i);
  caseFS.push(n);
  for (let r = 0; r < 3; r++) {
    const b0 = r * n, b1 = (r + 1) * n;
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      caseFV.push(b0 + i, b0 + j, b1 + j, b1 + i);
      caseFS.push(4);
    }
  }
  const topB = 3 * n;
  for (let i = 0; i < n; i++) caseFV.push(topB + i);
  caseFS.push(n);

  const kbCase = await createMeshObject(
    'KeyboardCase',
    {
      positions: new Float32Array(casePos),
      faceVertices: new Int32Array(caseFV),
      faceSizes: new Int32Array(caseFS),
    },
    mats.graphiteCase,
    col,
    false
  );
  kbCase.parent = root;

  // Dark switch plate sitting slightly recessed on top of wedge
  const plateSlope = Math.atan2(zBack - zFront, caseD);
  const plate = await createBeveledBox(
    'KeyboardPlate',
    keyAreaW + 0.002,
    keyAreaD + 0.002,
    0.002,
    0.0005,
    mats.plateDark,
    col,
    1
  );
  plate.parent = root;
  plate.location = [0, 0, (zFront + zBack) * 0.5 - 0.0003];
  plate.rotation_euler = [plateSlope, 0, 0];

  // Keycaps container tilted with plateSlope
  const keysPivot = D.objects.new('KeyboardKeysPivot', null);
  col.objects.link(keysPivot);
  keysPivot.parent = root;
  keysPivot.location = [0, 0, (zFront + zBack) * 0.5 + 0.0002];
  keysPivot.rotation_euler = [plateSlope, 0, 0];

  const bufs = {
    alpha: { positions: [], faceVertices: [], faceSizes: [] },
    mod: { positions: [], faceVertices: [], faceSizes: [] },
    jade: { positions: [], faceVertices: [], faceSizes: [] },
  };
  const layout = get75PercentLayout();
  const rowHeights = [0.0085, 0.0082, 0.0080, 0.0085, 0.0094, 0.0102];

  for (let r = 0; r < layout.length; r++) {
    const row = layout[r];
    const cy = -keyAreaD / 2 + (r + 0.5) * u;
    let cursorX = -keyAreaW / 2;
    for (const key of row) {
      const kw = key.w * u - gap;
      const kd = u - gap;
      const cx = cursorX + (key.w * u) / 2;
      appendSculptedKeycap(bufs[key.role], cx, cy, 0.0, kw, kd, rowHeights[r]);
      cursorX += key.w * u;
    }
  }

  const keyAlphaOb = await createMeshObject(
    'Keycaps_Alpha',
    {
      positions: new Float32Array(bufs.alpha.positions),
      faceVertices: new Int32Array(bufs.alpha.faceVertices),
      faceSizes: new Int32Array(bufs.alpha.faceSizes),
    },
    mats.keyAlpha,
    col,
    false
  );
  keyAlphaOb.parent = keysPivot;

  const keyModOb = await createMeshObject(
    'Keycaps_Mod',
    {
      positions: new Float32Array(bufs.mod.positions),
      faceVertices: new Int32Array(bufs.mod.faceVertices),
      faceSizes: new Int32Array(bufs.mod.faceSizes),
    },
    mats.keyMod,
    col,
    false
  );
  keyModOb.parent = keysPivot;

  const keyJadeOb = await createMeshObject(
    'Keycap_Esc',
    {
      positions: new Float32Array(bufs.jade.positions),
      faceVertices: new Int32Array(bufs.jade.faceVertices),
      faceSizes: new Int32Array(bufs.jade.faceSizes),
    },
    mats.keyJade,
    col,
    false
  );
  keyJadeOb.parent = keysPivot;

  return { root, kbCase, plate, keyAlphaOb, keyModOb, keyJadeOb, caseW, caseD };
}

async function buildMouse(mats, col) {
  const root = D.objects.new('MouseGroup', null);
  col.objects.link(root);

  // Smooth organic low-profile silhouette: parametric heightfield + rounded planform
  const nx = 22;
  const ny = 32;
  const halfW = 0.0305; // 61 mm wide
  const halfL = 0.0580; // 116 mm long
  const maxH = 0.0355;  // 35.5 mm tall

  const evalShellZ = (u, v) => {
    // u in [-1, 1] (X), v in [-1, 1] (Y: -1 front buttons, +1 palm rear)
    // Superellipse planform width scaling
    const waist = 1.0 - 0.08 * Math.exp(-Math.pow((v + 0.1) / 0.35, 2));
    const r2 = (u / waist) * (u / waist) + v * v * 0.92;
    const edgeFall = Math.max(0.0, 1.0 - Math.pow(Math.min(1.0, Math.hypot(u * 0.95, v * 0.96)), 3.8));
    // Longitudinal dome profile: lower at front (-1), peaks at v ≈ +0.18, drops smoothly at rear (+1)
    const hump =
      v < 0.18
        ? 0.36 + 0.64 * Math.pow((v + 1.0) / 1.18, 1.35)
        : Math.cos(((v - 0.18) / 0.82) * (Math.PI * 0.44));
    const crossDome = Math.pow(Math.max(0.0, 1.0 - u * u), 0.55);
    let z = maxH * hump * crossDome * Math.pow(edgeFall, 0.42);

    // Subtle L/R button split groove at front (v < -0.15, |u| < 0.06)
    if (v < -0.14 && Math.abs(u) < 0.085) {
      const g = Math.exp(-Math.pow(u / 0.025, 2)) * Math.min(1.0, (-0.14 - v) / 0.12);
      z -= 0.0014 * g;
    }
    // Scroll wheel recess slot (-0.65 < v < -0.32, |u| < 0.14)
    if (v > -0.68 && v < -0.30 && Math.abs(u) < 0.15) {
      const slotX = Math.exp(-Math.pow(u / 0.09, 4));
      const slotY = Math.exp(-Math.pow((v + 0.49) / 0.14, 4));
      z -= 0.0042 * slotX * slotY;
    }
    return Math.max(0.0005, z);
  };

  // Build closed dome + bottom surface using polar/grid disk mapped to rounded rectangle
  const rings = 14;
  const sectors = 40;
  const positions = [];
  // Center top vertex
  positions.push(0, 0, evalShellZ(0, 0));
  for (let r = 1; r <= rings; r++) {
    const t = r / rings;
    for (let s = 0; s < sectors; s++) {
      const theta = (s / sectors) * Math.PI * 2;
      const cu = Math.cos(theta);
      const cv = Math.sin(theta);
      // Squircle mapping
      const radScale = 1.0 / Math.pow(Math.pow(Math.abs(cu), 2.6) + Math.pow(Math.abs(cv), 2.6), 1 / 2.6);
      const u = Math.max(-1, Math.min(1, cu * radScale * t));
      const v = Math.max(-1, Math.min(1, cv * radScale * t));
      // Slight ergonomic taper (front slightly narrower than palm)
      const widthTaper = 1.0 - 0.06 * Math.max(0, -v);
      const x = u * halfW * widthTaper;
      const y = -v * halfL; // +v was palm rear? Wait: front is -Y toward viewer, palm rear is +Y!
      // Wait: if v = -1 is front (-Y, buttons toward monitor or toward viewer? Mouse buttons face AWAY (+Y) toward monitor!)
      // Let's make mouse buttons face +Y (away from viewer, toward monitor!)
      const yWorld = v * halfL; // v = -1 -> -Y (palm toward viewer), v = +1 -> +Y (buttons toward monitor)
      const z = r === rings ? 0.0012 : evalShellZ(u, -v); // -v so front (+Y) has buttons & wheel!
      positions.push(x, yWorld, z);
    }
  }
  // Bottom center vertex at Z = 0
  const bottomCenterIdx = positions.length / 3;
  positions.push(0, 0, 0.0);

  const faceVerts = [];
  const faceSizes = [];
  // Top fan
  for (let s = 0; s < sectors; s++) {
    const next = (s + 1) % sectors;
    faceVerts.push(0, 1 + s, 1 + next);
    faceSizes.push(3);
  }
  // Ring quads
  for (let r = 1; r < rings; r++) {
    const b0 = 1 + (r - 1) * sectors;
    const b1 = 1 + r * sectors;
    for (let s = 0; s < sectors; s++) {
      const next = (s + 1) % sectors;
      faceVerts.push(b0 + s, b1 + s, b1 + next, b0 + next);
      faceSizes.push(4);
    }
  }
  // Bottom cap fan
  const lastRing = 1 + (rings - 1) * sectors;
  for (let s = 0; s < sectors; s++) {
    const next = (s + 1) % sectors;
    faceVerts.push(bottomCenterIdx, lastRing + next, lastRing + s);
    faceSizes.push(3);
  }

  const mouseBody = await createMeshObject(
    'MouseBody',
    {
      positions: new Float32Array(positions),
      faceVertices: new Int32Array(faceVerts),
      faceSizes: new Int32Array(faceSizes),
    },
    mats.mouseMatte,
    col,
    true
  );
  mouseBody.parent = root;

  // Dark machined metal scroll wheel (protrudes ~3mm cleanly from recessed slot)
  bpy.ops.mesh.primitive_cylinder_add({
    vertices: 28,
    radius: 0.0078,
    depth: 0.0056,
    location: [0, 0.49 * halfL, 0.0148],
    rotation: [0, Math.PI / 2, 0],
  });
  const wheel = C.active_object;
  wheel.name = 'MouseScrollWheel';
  linkToCollection(wheel, col);
  wheel.parent = root;
  wheel.data.shade_smooth();
  assignMaterial(wheel, mats.darkMetal);

  return { root, mouseBody, wheel };
}

async function buildPhone(mats, col) {
  const root = D.objects.new('PhoneGroup', null);
  col.objects.link(root);

  const sw = DIMENSIONS.phoneScreenW;
  const sh = DIMENSIONS.phoneScreenH;
  const bz = DIMENSIONS.phoneBezel;
  const outerW = sw + bz * 2;
  const outerH = sh + bz * 2;
  const depth = DIMENSIONS.phoneDepth;

  // 1. PhoneScreen planar quad in XZ plane, facing -Y, exact 1080:2392 aspect ratio
  const screen = await createScreenQuad('PhoneScreen', sw, sh, mats.screenGlass, col);
  screen.parent = root;
  screen.location = [0, 0, 0];

  // 2. Front bezel obsidian glass border with subtle rounded OLED corner aperture
  const bezelArrays = buildBezelFrameArrays(
    outerW,
    outerH,
    DIMENSIONS.phoneCornerR,
    sw,
    sh,
    DIMENSIONS.phoneScreenCornerR,
    0.00025,
    8
  );
  const bezel = await createMeshObject('PhoneBezel', bezelArrays, mats.bezelGlass, col, false);
  bezel.parent = root;
  bezel.location = [0, 0, 0];

  // 3. Flat-edge chamfered anodized dark-titanium chassis behind y = 0
  const bodyPts = roundedRectPoints(outerW / 2, outerH / 2, DIMENSIONS.phoneCornerR, 8);
  const bodyArrays = buildRoundedLoopArrays(bodyPts, depth / 2, 0.00075, 'Y');
  const body = await createMeshObject('PhoneBody', bodyArrays, mats.titaniumRail, col, true);
  body.parent = root;
  body.location = [0, depth / 2 + 0.0001, 0];

  // 4. Subtle machined side buttons (right edge power + left edge volume)
  const powerBtn = await createBeveledBox(
    'PhonePowerButton',
    0.0014,
    0.0026,
    0.015,
    0.0004,
    mats.titaniumRail,
    col
  );
  powerBtn.parent = root;
  powerBtn.location = [outerW / 2 + 0.0003, depth / 2 + 0.0001, 0.018];

  const volUp = await createBeveledBox(
    'PhoneVolUpButton',
    0.0014,
    0.0026,
    0.012,
    0.0004,
    mats.titaniumRail,
    col
  );
  volUp.parent = root;
  volUp.location = [-outerW / 2 - 0.0003, depth / 2 + 0.0001, 0.028];

  const volDown = await createBeveledBox(
    'PhoneVolDownButton',
    0.0014,
    0.0026,
    0.012,
    0.0004,
    mats.titaniumRail,
    col
  );
  volDown.parent = root;
  volDown.location = [-outerW / 2 - 0.0003, depth / 2 + 0.0001, 0.011];

  // 5. USB-C port metallic rim centered on bottom edge (-Z)
  const usbPort = await createBeveledBox(
    'PhoneUsbPort',
    0.0092,
    0.0034,
    0.0014,
    0.0003,
    mats.bezelGlass,
    col
  );
  usbPort.parent = root;
  usbPort.location = [0, depth / 2 + 0.0001, -outerH / 2 + 0.0002];

  // Local coordinates of USB-C port exit point
  const usbPortLocal = [0, depth / 2 + 0.0001, -outerH / 2];

  return { root, screen, bezel, body, outerW, outerH, depth, usbPortLocal };
}

async function buildDeskStand(mats, col) {
  // Compact machined dark-anodized aluminum desk stand with open cable arch cutout underneath.
  const root = D.objects.new('StandGroup', null);
  col.objects.link(root);

  const standW = 0.072;
  const standD = 0.074;
  const archW = 0.028; // wide clean central cable cutout
  const sideW = (standW - archW) / 2; // 0.022 each side
  const cradleZ = 0.023; // 23mm clearance under phone bottom for right-angle USB-C plug & cable

  // Left & right machined base feet
  const footL = await createBeveledBox(
    'StandFootL',
    sideW,
    standD,
    0.006,
    0.0010,
    mats.anodizedStand,
    col
  );
  footL.parent = root;
  footL.location = [-(archW / 2 + sideW / 2), 0.022, 0.003];

  const footR = await createBeveledBox(
    'StandFootR',
    sideW,
    standD,
    0.006,
    0.0010,
    mats.anodizedStand,
    col
  );
  footR.parent = root;
  footR.location = [archW / 2 + sideW / 2, 0.022, 0.003];

  // Rear crossbar bridging feet behind cable arch
  const bridge = await createBeveledBox(
    'StandRearBridge',
    standW,
    0.020,
    0.006,
    0.0010,
    mats.anodizedStand,
    col
  );
  bridge.parent = root;
  bridge.location = [0, 0.049, 0.003];

  // Left & right cradle pillars supporting phone bottom edge at Z = cradleZ (leaving center arch open!)
  const pillarL = await createBeveledBox(
    'StandPillarL',
    sideW,
    0.026,
    cradleZ - 0.002,
    0.0012,
    mats.anodizedStand,
    col
  );
  pillarL.parent = root;
  pillarL.location = [-(archW / 2 + sideW / 2), 0.008, (cradleZ - 0.002) / 2 + 0.002];

  const pillarR = await createBeveledBox(
    'StandPillarR',
    sideW,
    0.026,
    cradleZ - 0.002,
    0.0012,
    mats.anodizedStand,
    col
  );
  pillarR.parent = root;
  pillarR.location = [archW / 2 + sideW / 2, 0.008, (cradleZ - 0.002) / 2 + 0.002];

  // Subtle front retention lips (1.8mm above cradleZ so they hold the 2.2mm bezel without overlapping PhoneScreen)
  const lipL = await createBeveledBox(
    'StandLipL',
    0.015,
    0.003,
    0.003,
    0.0005,
    mats.anodizedStand,
    col
  );
  lipL.parent = root;
  lipL.location = [-(archW / 2 + sideW / 2), -0.0022, cradleZ + 0.0003];

  const lipR = await createBeveledBox(
    'StandLipR',
    0.015,
    0.003,
    0.003,
    0.0005,
    mats.anodizedStand,
    col
  );
  lipR.parent = root;
  lipR.location = [archW / 2 + sideW / 2, -0.0022, cradleZ + 0.0003];

  // Rear vertical backrest arms supporting phone back
  const spineH = 0.072;
  const spineL = await createBeveledBox(
    'StandSpineL',
    0.014,
    0.007,
    spineH,
    0.0010,
    mats.anodizedStand,
    col
  );
  spineL.parent = root;
  spineL.location = [-0.018, 0.0118, cradleZ + spineH / 2 - 0.004];

  const spineR = await createBeveledBox(
    'StandSpineR',
    0.014,
    0.007,
    spineH,
    0.0010,
    mats.anodizedStand,
    col
  );
  spineR.parent = root;
  spineR.location = [0.018, 0.0118, cradleZ + spineH / 2 - 0.004];

  return { root, cradleZ, lipL, lipR, spineL, spineR, pillarL, pillarR, footL, footR, bridge };
}

async function buildUsbCPlug(mats, col) {
  const root = D.objects.new('UsbCPlugGroup', null);
  col.objects.link(root);

  // Metal USB-C neck collar seated into port
  const neck = await createBeveledBox(
    'UsbCNeck',
    0.0086,
    0.0030,
    0.0045,
    0.0004,
    mats.darkMetal,
    col
  );
  neck.parent = root;
  neck.location = [0, 0, -0.0015];

  // Sleek anodized right-angle L-housing (body extends along +X or -Y depending on rotation)
  const housing = await createBeveledBox(
    'UsbCHousing',
    0.0125,
    0.0066,
    0.0115,
    0.0010,
    mats.anodizedStand,
    col
  );
  housing.parent = root;
  housing.location = [0.0020, 0, -0.0085];

  // Subtle metallic strain-relief collar exiting +X side of right-angle housing
  bpy.ops.mesh.primitive_cylinder_add({
    vertices: 20,
    radius: 0.0026,
    depth: 0.0065,
    location: [0.0105, 0, -0.0095],
    rotation: [0, Math.PI / 2, 0],
  });
  const collar = C.active_object;
  collar.name = 'UsbCStrainRelief';
  linkToCollection(collar, col);
  collar.parent = root;
  collar.data.shade_smooth();
  assignMaterial(collar, mats.darkMetal);

  // Exit point in plug local space where braided cable starts
  const exitLocal = [0.0135, 0, -0.0095];

  return { root, neck, housing, collar, exitLocal };
}

export function buildOrUpdateCable(pointsWithHandles, mats, col, name = 'BraidedCable') {
  let ob = D.objects.get(name);
  if (ob) {
    const oldData = ob.data;
    D.objects.remove(ob, { do_unlink: true });
    if (oldData && oldData.users === 0) D.curves.remove(oldData);
  }
  const curve = D.curves.new(name, 'CURVE');
  curve.dimensions = '3D';
  curve.resolution_u = 36;
  curve.bevel_depth = DIMENSIONS.cableRadius;
  curve.bevel_resolution = 6;
  curve.use_fill_caps = true;

  const spline = curve.splines.new('BEZIER');
  spline.bezier_points.add(pointsWithHandles.length - 1);

  for (let i = 0; i < pointsWithHandles.length; i++) {
    const pt = pointsWithHandles[i];
    const bp = spline.bezier_points[i];
    bp.co = pt.co;
    if (pt.left && pt.right) {
      bp.handle_left_type = 'FREE';
      bp.handle_right_type = 'FREE';
      bp.handle_left = pt.left;
      bp.handle_right = pt.right;
    } else {
      bp.handle_left_type = 'AUTO';
      bp.handle_right_type = 'AUTO';
    }
  }

  ob = D.objects.new(name, curve);
  col.objects.link(ob);
  assignMaterial(ob, mats.braidedCable);
  return ob;
}

// ---------- Lighting Setup ----------

function createAreaLight(name, location, target, energy, sizeX, sizeY, colorRgb, col) {
  const ld = D.lights.new(name, 'AREA');
  ld.energy = energy;
  ld.shape = 'RECTANGLE';
  ld.size = sizeX;
  ld.size_y = sizeY;
  ld.color = colorRgb;
  const lo = D.objects.new(name, ld);
  col.objects.link(lo);
  lo.location = location;
  lo.rotation_euler = Vector(target).sub(Vector(location)).to_track_quat('-Z', 'Y').to_euler();
  lo.visible_camera = false;
  return lo;
}

function buildStudioLights(col) {
  // Soft overhead studio softbox (neutral warm-white 5400K feel)
  const overheadSoftbox = createAreaLight(
    'Light_OverheadSoftbox',
    [0.05, -0.15, 0.95],
    [0.05, 0.15, 0.05],
    26.0,
    1.25,
    0.85,
    [0.98, 0.98, 0.97],
    col
  );

  // Cool-neutral rim key sculpting aluminum chamfers & phone titanium rails
  const rimKey = createAreaLight(
    'Light_CoolRimKey',
    [-0.75, 0.35, 0.58],
    [-0.08, -0.05, 0.08],
    22.0,
    0.65,
    0.55,
    [0.86, 0.94, 0.96],
    col
  );

  // Right gentle architectural fill
  const fillRight = createAreaLight(
    'Light_FillRight',
    [0.90, -0.35, 0.52],
    [0.10, 0.15, 0.06],
    14.0,
    0.90,
    0.60,
    [0.92, 0.96, 0.95],
    col
  );

  // Ambient monitor screen spill illuminating keyboard keycaps
  const screenSpill = createAreaLight(
    'Light_MonitorSpill',
    [0.14, 0.52, 0.28],
    [0.14, 0.24, 0.01],
    3.6,
    0.56,
    0.30,
    [0.72, 0.90, 0.84],
    col
  );

  // Gentle studio backdrop graze so wall stays rich #111C18 without black crush
  const backdropWash = createAreaLight(
    'Light_BackdropWash',
    [0.0, 0.35, 0.92],
    [0.0, 0.98, 0.35],
    16.0,
    2.2,
    0.45,
    [0.74, 0.92, 0.85],
    col
  );

  return { overheadSoftbox, rimKey, fillRight, screenSpill, backdropWash };
}

// ---------- Cycles OPTIX & Color Management ----------

export function configureCyclesOptix(samples = 128) {
  C.scene.render.engine = 'CYCLES';
  C.scene.cycles.device = 'GPU';
  C.scene.cycles.use_denoising = true;
  C.scene.cycles.denoiser = 'OPENIMAGEDENOISE';
  C.scene.cycles.samples = samples;
  C.scene.cycles.use_adaptive_sampling = true;
  C.scene.cycles.adaptive_threshold = 0.012;
  C.scene.cycles.sample_clamp_direct = 10.0;
  C.scene.cycles.sample_clamp_indirect = 4.0;
  C.scene.cycles.max_bounces = 6;
  C.scene.cycles.diffuse_bounces = 3;
  C.scene.cycles.glossy_bounces = 3;
  C.scene.cycles.transmission_bounces = 4;

  // Color management: AgX calibrated to harmonize with #111C18 without black crush
  C.scene.view_settings.view_transform = 'AgX';
  C.scene.view_settings.look = 'None';
  C.scene.view_settings.exposure = -0.15;
  C.scene.view_settings.gamma = 1.0;

  // Subtle dark world ambient so deep shadows keep dark jade-slate detail
  const world = C.scene.world || D.worlds.new('StudioWorld');
  C.scene.world = world;
  world.use_nodes = true;
  const bg = world.node_tree.nodes.get('Background');
  if (bg) {
    bg.inputs.get('Color').default_value = srgbToLinear('#0C1411');
    bg.inputs.get('Strength').default_value = 0.22;
  }
}

// ---------- Camera & Projection Helpers ----------

export function getScreenWorldCorners(screenObj) {
  C.view_layer.update();
  const mw = screenObj.matrix_world;
  const localVerts = Array.from(screenObj.data.vertices).map((v) => v.co.copy());
  const worldVerts = localVerts.map((v) => mw.matmul(v));
  // Sort into top-left, top-right, bottom-right, bottom-left in XZ (Z high = top, X low = left)
  const xs = worldVerts.map((v) => v.x);
  const zs = worldVerts.map((v) => v.z);
  const minX = Math.min(...xs);
  const maxX = Math.max(...xs);
  const minZ = Math.min(...zs);
  const maxZ = Math.max(...zs);
  const avgY = worldVerts.reduce((s, v) => s + v.y, 0) / worldVerts.length;
  return {
    topLeft: Vector([minX, avgY, maxZ]),
    topRight: Vector([maxX, avgY, maxZ]),
    bottomRight: Vector([maxX, avgY, minZ]),
    bottomLeft: Vector([minX, avgY, minZ]),
    worldVerts,
  };
}

export function projectWorldPoint(camObj, pt) {
  C.view_layer.update();
  const resX = C.scene.render.resolution_x;
  const resY = C.scene.render.resolution_y;
  const co = world_to_camera_view(C.scene, camObj, Vector(pt));
  return {
    x: co.x * resX,
    y: (1.0 - co.y) * resY,
    depth: co.z,
  };
}

export function projectScreenRect(camObj, screenObj, cornerRadiusWorld = 0) {
  const { topLeft, topRight, bottomRight, bottomLeft } = getScreenWorldCorners(screenObj);
  const tl = projectWorldPoint(camObj, topLeft);
  const tr = projectWorldPoint(camObj, topRight);
  const br = projectWorldPoint(camObj, bottomRight);
  const bl = projectWorldPoint(camObj, bottomLeft);

  const keystoneErrors = [
    Math.abs(tl.y - tr.y),
    Math.abs(bl.y - br.y),
    Math.abs(tl.x - bl.x),
    Math.abs(tr.x - br.x),
  ];
  const maxKeystonePx = Math.max(...keystoneErrors);

  const x = (tl.x + bl.x) * 0.5;
  const y = (tl.y + tr.y) * 0.5;
  const width = (tr.x + br.x) * 0.5 - x;
  const height = (bl.y + br.y) * 0.5 - y;

  const worldWidth = topRight.x - topLeft.x;
  const rx = cornerRadiusWorld > 0 ? (cornerRadiusWorld / worldWidth) * width : 0;

  return {
    rect: {
      x: Number(x.toFixed(3)),
      y: Number(y.toFixed(3)),
      width: Number(width.toFixed(3)),
      height: Number(height.toFixed(3)),
      rx: Number(rx.toFixed(2)),
    },
    maxKeystonePx,
    corners: { tl, tr, br, bl },
  };
}

// ---------- Pose Helpers ----------

export function setMonitorPose(rig, x, y, screenCenterZ = null) {
  const z = screenCenterZ ?? rig.monitor.elevZ;
  rig.monitor.root.location = [x, y, z];
  rig.monitor.root.rotation_euler = [0, 0, 0];
  // Keep monitor spill light synced in front of monitor
  rig.lights.screenSpill.location = [x, y - 0.04, z];
  rig.lights.screenSpill.rotation_euler = Vector([x, y - 0.30, 0.01])
    .sub(Vector(rig.lights.screenSpill.location))
    .to_track_quat('-Z', 'Y')
    .to_euler();
}

export function setHierarchyHidden(root, hidden) {
  if (!root) return;
  root.hide_render = hidden;
  root.hide_viewport = hidden;
  for (const child of Array.from(root.children)) {
    setHierarchyHidden(child, hidden);
  }
}

export function setPhonePortraitOnStand(rig, x, y, cablePoints) {
  const { phone, stand, usbPlug, mats, collections } = rig;
  setHierarchyHidden(stand.root, false);
  stand.root.location = [x, y, 0];
  stand.root.rotation_euler = [0, 0, 0];
  stand.lipL.location = [-0.025, -0.0022, stand.cradleZ + 0.0003];
  stand.lipR.location = [0.025, -0.0022, stand.cradleZ + 0.0003];

  const phoneCenterZ = stand.cradleZ + phone.outerH / 2;
  phone.root.location = [x, y, phoneCenterZ];
  phone.root.rotation_euler = [0, 0, 0];

  // Seat USB-C plug cleanly in bottom USB-C port, angled toward +X (or -X / +Y)
  setHierarchyHidden(usbPlug.root, false);
  usbPlug.root.location = [
    x + phone.usbPortLocal[0],
    y + phone.usbPortLocal[1],
    phoneCenterZ + phone.usbPortLocal[2],
  ];
  // Point strain relief along +X (to curve gently out underneath stand arch and toward viewer)
  usbPlug.root.rotation_euler = [0, 0, -Math.PI * 0.18];

  C.view_layer.update();
  const exitWorld = usbPlug.root.matrix_world.matmul(Vector(usbPlug.exitLocal));
  const pts = [
    {
      co: [exitWorld.x, exitWorld.y, exitWorld.z],
      left: [exitWorld.x - 0.008, exitWorld.y + 0.005, exitWorld.z + 0.003],
      right: [exitWorld.x + 0.014, exitWorld.y - 0.008, exitWorld.z - 0.004],
    },
    ...cablePoints,
  ];
  buildOrUpdateCable(pts, mats, collections.props);
  return { usbPortWorld: [x, y + phone.usbPortLocal[1], phoneCenterZ + phone.usbPortLocal[2]], exitWorld };
}

export function setPhoneLandscapeOnStand(rig, x, y, cablePoints) {
  const { phone, stand, usbPlug, mats, collections } = rig;
  setHierarchyHidden(stand.root, false);
  stand.root.location = [x, y, 0];
  stand.root.rotation_euler = [0, 0, 0];
  stand.lipL.location = [-0.025, -0.0022, stand.cradleZ + 0.0003];
  stand.lipR.location = [0.025, -0.0022, stand.cradleZ + 0.0003];

  // In landscape, phone rests lower on stand (short edge = outerW = 0.0724)
  // Rotate -90 deg around Y so bottom USB-C port is on the RIGHT (+X) while PhoneScreen still faces -Y!
  const phoneCenterZ = stand.cradleZ + phone.outerW / 2;
  phone.root.location = [x, y, phoneCenterZ];
  phone.root.rotation_euler = [0, -Math.PI / 2, 0];

  // Seat USB-C plug into right port (+X) pointing down toward the desk!
  C.view_layer.update();
  const portWorld = phone.root.matrix_world.matmul(Vector(phone.usbPortLocal));
  setHierarchyHidden(usbPlug.root, false);
  usbPlug.root.location = [portWorld.x, portWorld.y, portWorld.z];
  // Rotate X by PI then Y by +PI/2: local -Z (body) extends +X outside port, local +X (exit) points -Z down!
  usbPlug.root.rotation_euler = [Math.PI, Math.PI / 2, 0];

  C.view_layer.update();
  const exitWorld = usbPlug.root.matrix_world.matmul(Vector(usbPlug.exitLocal));
  const pts = [
    {
      co: [exitWorld.x, exitWorld.y, exitWorld.z],
      left: [exitWorld.x, exitWorld.y, exitWorld.z + 0.015],
      right: [exitWorld.x + 0.002, exitWorld.y - 0.006, exitWorld.z - 0.018],
    },
    ...cablePoints,
  ];
  buildOrUpdateCable(pts, mats, collections.props);
  return { usbPortWorld: [portWorld.x, portWorld.y, portWorld.z], exitWorld };
}

export function setPhoneFlatOnDesk(rig, x, y, yawRad, hideStandAndCable = true) {
  const { phone, stand, usbPlug } = rig;
  if (hideStandAndCable) {
    setHierarchyHidden(stand.root, true);
    setHierarchyHidden(usbPlug.root, true);
    const cable = D.objects.get('BraidedCable');
    if (cable) {
      cable.hide_render = true;
      cable.hide_viewport = true;
    }
  }
  // Screen faces +Z (rotate -90 deg around X, then Z yaw)
  // Phone depth goes along Y in local space [0 .. depth], so rotating -90 around X puts back at Z=0 and screen at Z=+depth!
  phone.root.location = [x, y, phone.depth + 0.0001];
  phone.root.rotation_euler = [-Math.PI / 2, 0, yawRad];
}

// ---------- Main Rig Builder ----------

export async function buildDeskRig(options = {}) {
  const samples = options.samples ?? 128;
  await ba.session.reset({ width: 1920, height: 1080, fps: 30 });
  configureCyclesOptix(samples);

  const colStudio = getOrCreateCollection('Studio');
  const colProps = getOrCreateCollection('DeskProps');
  const colLights = getOrCreateCollection('Lights');

  const mats = createMaterials();
  const env = await buildDeskAndBackdrop(mats, colStudio);
  const monitor = await buildMonitor(mats, colProps);
  const keyboard = await buildKeyboard(mats, colProps);
  const mouse = await buildMouse(mats, colProps);
  const phone = await buildPhone(mats, colProps);
  const stand = await buildDeskStand(mats, colProps);
  const usbPlug = await buildUsbCPlug(mats, colProps);
  const lights = buildStudioLights(colLights);

  // Create main camera
  const camData = D.cameras.new('MainCamera');
  camData.lens = 45;
  camData.sensor_width = 36;
  camData.sensor_fit = 'HORIZONTAL';
  camData.clip_start = 0.01;
  camData.clip_end = 50.0;
  const camera = D.objects.new('MainCamera', camData);
  colStudio.objects.link(camera);
  C.scene.camera = camera;

  // Default desk layout
  keyboard.root.location = [0.13, 0.23, 0.0];
  keyboard.root.rotation_euler = [0, 0, 0];

  mouse.root.location = [0.365, 0.22, 0.0];
  mouse.root.rotation_euler = [0, 0, 0.08];

  const rig = {
    mats,
    collections: { studio: colStudio, props: colProps, lights: colLights },
    env,
    monitor,
    keyboard,
    mouse,
    phone,
    stand,
    usbPlug,
    lights,
    camera,
  };

  setMonitorPose(rig, 0.14, 0.56);
  setPhonePortraitOnStand(rig, -0.22, -0.16, [
    { co: [-0.175, -0.19, 0.0020] },
    { co: [-0.115, -0.26, 0.0018] },
    { co: [-0.075, -0.45, 0.0018] },
  ]);

  C.view_layer.update();
  return rig;
}

export function getRigRefs() {
  const sw = DIMENSIONS.monitorScreenW;
  const sh = DIMENSIONS.monitorScreenH;
  const bz = DIMENSIONS.monitorBezel;
  const monElevZ = sh / 2 + bz + 0.068;

  const phOuterW = DIMENSIONS.phoneScreenW + DIMENSIONS.phoneBezel * 2;
  const phOuterH = DIMENSIONS.phoneScreenH + DIMENSIONS.phoneBezel * 2;

  return {
    mats: {
      slateDesk: D.materials.get('Mat_SlateDesk'),
      backdrop: D.materials.get('Mat_Backdrop'),
      screenGlass: D.materials.get('Mat_ScreenGlass'),
      bezelGlass: D.materials.get('Mat_BezelGlass'),
      graphiteCase: D.materials.get('Mat_GraphiteCase'),
      plateDark: D.materials.get('Mat_PlateDark'),
      keyAlpha: D.materials.get('Mat_KeyAlpha'),
      keyMod: D.materials.get('Mat_KeyMod'),
      keyJade: D.materials.get('Mat_KeyJade'),
      mouseMatte: D.materials.get('Mat_MouseMatte'),
      darkMetal: D.materials.get('Mat_DarkMetal'),
      titaniumRail: D.materials.get('Mat_TitaniumRail'),
      anodizedStand: D.materials.get('Mat_AnodizedStand'),
      braidedCable: D.materials.get('Mat_BraidedCable'),
    },
    collections: {
      studio: D.collections.get('Studio'),
      props: D.collections.get('DeskProps'),
      lights: D.collections.get('Lights'),
    },
    env: {
      desk: D.objects.get('DeskSurface'),
      backdrop: D.objects.get('StudioBackdrop'),
    },
    monitor: {
      root: D.objects.get('MonitorGroup'),
      screen: D.objects.get('MonitorScreen'),
      bezel: D.objects.get('MonitorBezel'),
      body: D.objects.get('MonitorBody'),
      standBase: D.objects.get('MonitorStandBase'),
      standCol: D.objects.get('MonitorStandColumn'),
      standNeck: D.objects.get('MonitorStandNeck'),
      elevZ: monElevZ,
    },
    keyboard: {
      root: D.objects.get('KeyboardGroup'),
      kbCase: D.objects.get('KeyboardCase'),
      plate: D.objects.get('KeyboardPlate'),
      keyAlphaOb: D.objects.get('Keycaps_Alpha'),
      keyModOb: D.objects.get('Keycaps_Mod'),
      keyJadeOb: D.objects.get('Keycap_Esc'),
    },
    mouse: {
      root: D.objects.get('MouseGroup'),
      mouseBody: D.objects.get('MouseBody'),
      wheel: D.objects.get('MouseScrollWheel'),
    },
    phone: {
      root: D.objects.get('PhoneGroup'),
      screen: D.objects.get('PhoneScreen'),
      bezel: D.objects.get('PhoneBezel'),
      body: D.objects.get('PhoneBody'),
      outerW: phOuterW,
      outerH: phOuterH,
      depth: DIMENSIONS.phoneDepth,
      usbPortLocal: [0, DIMENSIONS.phoneDepth / 2 + 0.0001, -phOuterH / 2],
    },
    stand: {
      root: D.objects.get('StandGroup'),
      cradleZ: 0.023,
      lipL: D.objects.get('StandLipL'),
      lipR: D.objects.get('StandLipR'),
      spineL: D.objects.get('StandSpineL'),
      spineR: D.objects.get('StandSpineR'),
      pillarL: D.objects.get('StandPillarL'),
      pillarR: D.objects.get('StandPillarR'),
      footL: D.objects.get('StandFootL'),
      footR: D.objects.get('StandFootR'),
      bridge: D.objects.get('StandRearBridge'),
    },
    usbPlug: {
      root: D.objects.get('UsbCPlugGroup'),
      neck: D.objects.get('UsbCNeck'),
      housing: D.objects.get('UsbCHousing'),
      collar: D.objects.get('UsbCStrainRelief'),
      exitLocal: [0.0135, 0, -0.0095],
    },
    lights: {
      overheadSoftbox: D.objects.get('Light_OverheadSoftbox'),
      rimKey: D.objects.get('Light_CoolRimKey'),
      fillRight: D.objects.get('Light_FillRight'),
      screenSpill: D.objects.get('Light_MonitorSpill'),
      backdropWash: D.objects.get('Light_BackdropWash'),
    },
    camera: D.objects.get('MainCamera'),
  };
}
