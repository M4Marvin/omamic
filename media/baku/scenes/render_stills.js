import bpy from 'bpy';
import { Vector, Euler, Matrix } from 'mathutils';
import {
  DIMENSIONS,
  PALETTE,
  srgbToLinear,
  buildDeskRig,
  getRigRefs,
  setMonitorPose,
  setHierarchyHidden,
  buildOrUpdateCable,
} from './desk_rig.js';

const TEXTURES_DIR = '/home/marvin/codes/omamic/media/baku/textures';
const PHASE5A_DIR = '/home/marvin/codes/omamic/docs/reports/phase-5a';
const OUT_DIR = '/home/marvin/codes/omamic/docs/media';
const PREVIEW_DIR = '/home/marvin/codes/omamic/media/baku/plates/_preview';

const TEX_PATHS = {
  osakaPortrait: `${PHASE5A_DIR}/02-console-both-osaka.png`,
  flexokiPortrait: `${PHASE5A_DIR}/03-console-both-flexoki-light.png`,
  osakaLandscape: `${TEXTURES_DIR}/console-landscape-osaka.png`,
  monitorDesktop: `${TEXTURES_DIR}/monitor-desktop-osaka.png`,
};

function configureCalibratedCyclesOptix(samples = 128) {
  C.scene.render.engine = 'CYCLES';
  C.scene.cycles.device = 'GPU';
  C.scene.cycles.use_denoising = true;
  C.scene.cycles.denoiser = 'OPENIMAGEDENOISE';
  C.scene.cycles.samples = samples;
  C.scene.cycles.use_adaptive_sampling = true;
  C.scene.cycles.adaptive_threshold = 0.01;
  C.scene.cycles.sample_clamp_direct = 10.0;
  C.scene.cycles.sample_clamp_indirect = 4.0;
  C.scene.cycles.max_bounces = 6;
  C.scene.cycles.diffuse_bounces = 3;
  C.scene.cycles.glossy_bounces = 3;
  C.scene.cycles.transmission_bounces = 4;

  // Standard view transform preserves exact osaka-jade (#111C18 / #509475) and
  // flexoki-light (#FFFCF0 / #205EA6) hex values on emissive displays without clipping/washout.
  C.scene.view_settings.view_transform = 'Standard';
  C.scene.view_settings.look = 'None';
  C.scene.view_settings.exposure = 0.0;
  C.scene.view_settings.gamma = 1.0;

  const world = C.scene.world || D.worlds.new('StudioWorld');
  C.scene.world = world;
  world.use_nodes = true;
  const bg = world.node_tree.nodes.get('Background');
  if (bg) {
    bg.inputs.get('Color').default_value = srgbToLinear('#0B1310');
    bg.inputs.get('Strength').default_value = 0.14;
  }
}

function loadImageCached(filepath) {
  for (const img of Array.from(D.images)) {
    if (img.filepath === filepath) return img;
  }
  const img = D.images.load(filepath);
  img.colorspace_settings.name = 'sRGB';
  return img;
}

function makeScreenImageMaterial(name, filepath, emissionStrength = 1.0, specular = 0.03, roughness = 0.16) {
  const existing = D.materials.get(name);
  if (existing) {
    const bsdf = existing.node_tree?.nodes?.get('Principled BSDF');
    if (bsdf) {
      bsdf.inputs.get('Emission Strength').default_value = emissionStrength;
      bsdf.inputs.get('Specular IOR Level').default_value = specular;
      bsdf.inputs.get('Roughness').default_value = roughness;
    }
    return existing;
  }

  const mat = D.materials.new(name);
  mat.use_nodes = true;
  const nt = mat.node_tree;
  const bsdf = nt.nodes.get('Principled BSDF');
  bsdf.inputs.get('Base Color').default_value = [0.0, 0.0, 0.0, 1.0];
  bsdf.inputs.get('Metallic').default_value = 0.0;
  bsdf.inputs.get('Roughness').default_value = roughness;
  bsdf.inputs.get('Specular IOR Level').default_value = specular;
  bsdf.inputs.get('Emission Strength').default_value = emissionStrength;

  const texNode = nt.nodes.new('ShaderNodeTexImage');
  texNode.image = loadImageCached(filepath);
  texNode.extension = 'EXTEND';
  texNode.interpolation = 'Cubic';
  nt.links.new(texNode.outputs.get('Color'), bsdf.inputs.get('Emission Color'));

  return mat;
}

function assignMaterial(ob, mat) {
  if (!ob) return;
  if (ob.data.materials.length === 0) {
    ob.data.materials.append(mat);
  } else {
    ob.data.materials[0] = mat;
  }
}

function setQuadUvs(meshObj, uvPairs) {
  const uvLayer = meshObj.data.uv_layers[0];
  if (!uvLayer) return;
  for (let i = 0; i < 4; i++) {
    uvLayer.data[i].uv = [uvPairs[i * 2], uvPairs[i * 2 + 1]];
  }
}

const PORTRAIT_UVS = [0, 0, 1, 0, 1, 1, 0, 1];
// When phone.root rotates -90 deg around local Y (for landscape with USB-C on +X right),
// v0=(-hw,0,-hh) -> world bottom-right (1,0), v1 -> top-right (1,1), v2 -> top-left (0,1), v3 -> bottom-left (0,0).
const LANDSCAPE_UVS = [1, 0, 1, 1, 0, 1, 0, 0];

function aimCamera(camObj, location, target, lens = 50, dof = null) {
  camObj.location = location;
  camObj.rotation_euler = Vector(target)
    .sub(Vector(location))
    .to_track_quat('-Z', 'Y')
    .to_euler();
  camObj.data.lens = lens;
  camObj.data.sensor_width = 36;
  camObj.data.sensor_fit = 'HORIZONTAL';
  camObj.data.shift_x = 0;
  camObj.data.shift_y = 0;
  if (dof && dof.enabled) {
    camObj.data.dof.use_dof = true;
    camObj.data.dof.focus_distance = dof.focusDistance ?? Vector(target).sub(Vector(location)).length;
    camObj.data.dof.aperture_fstop = dof.fstop ?? 4.5;
  } else {
    camObj.data.dof.use_dof = false;
  }
  C.view_layer.update();
}

function aimLight(lightObj, location, target, energy = null, colorRgb = null, sizeX = null, sizeY = null) {
  if (!lightObj) return;
  lightObj.location = location;
  lightObj.rotation_euler = Vector(target)
    .sub(Vector(location))
    .to_track_quat('-Z', 'Y')
    .to_euler();
  if (energy !== null) lightObj.data.energy = energy;
  if (colorRgb !== null) lightObj.data.color = colorRgb;
  if (sizeX !== null) lightObj.data.size = sizeX;
  if (sizeY !== null) lightObj.data.size_y = sizeY;
}

// Compute tilted phone + tilted stand cradle assembly so the phone leans back naturally at `tiltDeg`
// from horizontal (e.g. 68 deg -> 22 deg lean back from vertical) with feet flat at Z=0 and zero gaps/intersections.
function setupStandCradlePivot(stand) {
  let pivot = D.objects.get('StandCradlePivot');
  if (!pivot) {
    pivot = D.objects.new('StandCradlePivot', null);
    stand.root.users_collection[0].objects.link(pivot);
    pivot.parent = stand.root;
    pivot.location = [0, 0.004, stand.cradleZ];
    for (const part of [stand.lipL, stand.lipR, stand.spineL, stand.spineR]) {
      const worldLoc = part.location.copy();
      part.parent = pivot;
      part.location = [
        worldLoc.x,
        worldLoc.y - 0.004,
        worldLoc.z - stand.cradleZ,
      ];
    }
  }
  return pivot;
}

function eulerArray(mat) {
  const e = mat.to_euler();
  return [e.x, e.y, e.z];
}

function posePhoneOnTiltedStand(rig, x, y, {
  yawDeg = 0,
  tiltBackDeg = 22, // 90 - 22 = 68 deg from desk
  landscape = false,
  cablePoints = [],
  showCable = true,
}) {
  const { phone, stand, usbPlug, mats, collections } = rig;
  setHierarchyHidden(stand.root, false);
  setHierarchyHidden(phone.root, false);

  const pivot = setupStandCradlePivot(stand);
  const yawRad = (yawDeg * Math.PI) / 180;
  const tiltRad = (-tiltBackDeg * Math.PI) / 180; // negative X rotation tilts top toward +Y

  stand.root.location = [x, y, 0];
  stand.root.rotation_euler = [0, 0, yawRad];

  // Position lips symmetrically (wide enough in landscape too)
  stand.lipL.location = [-0.025, -0.0022 - 0.004, 0.0003];
  stand.lipR.location = [0.025, -0.0022 - 0.004, 0.0003];
  pivot.rotation_euler = [tiltRad, 0, 0];

  // Position phone in pivot local space: bottom rests at local z = 0, front face at y = -0.004
  const halfHeightInStand = landscape ? phone.outerW / 2 : phone.outerH / 2;
  const phoneLocalInPivot = Vector([0, -0.004, halfHeightInStand]);

  C.view_layer.update();
  const phoneWorldLoc = pivot.matrix_world.matmul(phoneLocalInPivot);
  phone.root.location = [phoneWorldLoc.x, phoneWorldLoc.y, phoneWorldLoc.z];

  // Compose rotation: yaw around world Z, then tiltBack around local X, then (if landscape) -90 around local Y
  const matRot = Matrix.Rotation(yawRad, 4, 'Z')
    .matmul(Matrix.Rotation(tiltRad, 4, 'X'))
    .matmul(landscape ? Matrix.Rotation(-Math.PI / 2, 4, 'Y') : Matrix.Identity(4));
  phone.root.rotation_euler = eulerArray(matRot);

  // Set screen UV orientation
  setQuadUvs(phone.screen, landscape ? LANDSCAPE_UVS : PORTRAIT_UVS);

  C.view_layer.update();

  if (showCable) {
    setHierarchyHidden(usbPlug.root, false);
    const portWorld = phone.root.matrix_world.matmul(Vector(phone.usbPortLocal));
    usbPlug.root.location = [portWorld.x, portWorld.y, portWorld.z];

    if (landscape) {
      // Plug sits in right (+X) port: match desk_rig Euler XYZ = [PI, PI/2, 0] -> Rz(yaw) * Rx(tilt) * Ry(PI/2) * Rx(PI)
      // Local -Z (housing) extends +X outside port; local +X (strain relief exit) points -Z down toward desk.
      const plugRot = Matrix.Rotation(yawRad, 4, 'Z')
        .matmul(Matrix.Rotation(tiltRad, 4, 'X'))
        .matmul(Matrix.Rotation(Math.PI / 2, 4, 'Y'))
        .matmul(Matrix.Rotation(Math.PI, 4, 'X'));
      usbPlug.root.rotation_euler = eulerArray(plugRot);
    } else {
      // Plug sits in bottom port pointing strain relief toward +X and slightly forward (-Y)
      const plugRot = Matrix.Rotation(yawRad, 4, 'Z')
        .matmul(Matrix.Rotation(tiltRad, 4, 'X'))
        .matmul(Matrix.Rotation(-Math.PI * 0.16, 4, 'Z'));
      usbPlug.root.rotation_euler = eulerArray(plugRot);
    }

    C.view_layer.update();
    const exitWorld = usbPlug.root.matrix_world.matmul(Vector(usbPlug.exitLocal));
    const exitDir = usbPlug.root.matrix_world.to_3x3().matmul(Vector([1, 0, 0])).normalized();

    const firstPt = {
      co: [exitWorld.x, exitWorld.y, exitWorld.z],
      left: [
        exitWorld.x - exitDir.x * 0.010,
        exitWorld.y - exitDir.y * 0.010,
        exitWorld.z - exitDir.z * 0.010,
      ],
      right: [
        exitWorld.x + exitDir.x * 0.016,
        exitWorld.y + exitDir.y * 0.016,
        exitWorld.z + exitDir.z * 0.016,
      ],
    };

    const cable = buildOrUpdateCable([firstPt, ...cablePoints], mats, collections.props, 'BraidedCable');
    cable.hide_render = false;
    cable.hide_viewport = false;
  } else {
    setHierarchyHidden(usbPlug.root, true);
    const cable = D.objects.get('BraidedCable');
    if (cable) {
      cable.hide_render = true;
      cable.hide_viewport = true;
    }
  }
}

function duplicateHierarchy(srcRoot, nameSuffix, col) {
  const map = new Map();
  const cloneNode = (obj, parentClone) => {
    const dataCopy = obj.data ? obj.data.copy() : null;
    const obCopy = D.objects.new(`${obj.name}_${nameSuffix}`, dataCopy);
    col.objects.link(obCopy);
    obCopy.location = obj.location.copy();
    obCopy.rotation_euler = obj.rotation_euler.copy();
    obCopy.scale = obj.scale.copy();
    if (parentClone) obCopy.parent = parentClone;
    map.set(obj.name, obCopy);
    for (const ch of Array.from(obj.children)) {
      cloneNode(ch, obCopy);
    }
    return obCopy;
  };
  const rootCopy = cloneNode(srcRoot, null);
  return { root: rootCopy, map };
}

function removeDuplicateIfExists(suffix) {
  for (const ob of Array.from(D.objects)) {
    if (ob.name.endsWith(`_${suffix}`)) {
      D.objects.remove(ob, { do_unlink: true });
    }
  }
}

function setResolution(w, h) {
  C.scene.render.resolution_x = w;
  C.scene.render.resolution_y = h;
  C.scene.render.resolution_percentage = 100;
}

function restoreBaseDeskMaterials(rig) {
  // Ensure desk & backdrop use original dark #111C18 / slate materials
  rig.env.desk.data.materials[0] = rig.mats.slateDesk;
  rig.env.backdrop.data.materials[0] = rig.mats.backdrop;
}

function makeNeutralSlateMaterial() {
  const name = 'Mat_NeutralArchitecturalStone';
  const existing = D.materials.get(name);
  if (existing) return existing;

  const mat = D.materials.new(name);
  mat.use_nodes = true;
  const nt = mat.node_tree;
  const bsdf = nt.nodes.get('Principled BSDF');
  bsdf.inputs.get('Metallic').default_value = 0.0;
  bsdf.inputs.get('Specular IOR Level').default_value = 0.18;

  const tc = nt.nodes.new('ShaderNodeTexCoord');
  const macro = nt.nodes.new('ShaderNodeTexNoise');
  macro.inputs.get('Scale').default_value = 3.2;
  macro.inputs.get('Detail').default_value = 6.0;
  macro.inputs.get('Roughness').default_value = 0.65;
  nt.links.new(tc.outputs.get('Object'), macro.inputs.get('Vector'));

  // Neutral matte architectural stone (#1E2221 to #262B29) so both dark osaka-jade and light flexoki-light pop
  const mix = nt.nodes.new('ShaderNodeMix');
  mix.data_type = 'RGBA';
  mix.inputs.get('A').default_value = srgbToLinear('#1B1F1E');
  mix.inputs.get('B').default_value = srgbToLinear('#252A29');
  nt.links.new(macro.outputs.get('Fac'), mix.inputs.get('Factor'));
  nt.links.new(mix.outputs.get('Result'), bsdf.inputs.get('Base Color'));

  const roughMap = nt.nodes.new('ShaderNodeMapRange');
  roughMap.inputs.get('From Min').default_value = 0.2;
  roughMap.inputs.get('From Max').default_value = 0.8;
  roughMap.inputs.get('To Min').default_value = 0.78;
  roughMap.inputs.get('To Max').default_value = 0.88;
  nt.links.new(macro.outputs.get('Fac'), roughMap.inputs.get('Value'));
  nt.links.new(roughMap.outputs.get('Result'), bsdf.inputs.get('Roughness'));

  const micro = nt.nodes.new('ShaderNodeTexNoise');
  micro.inputs.get('Scale').default_value = 240.0;
  micro.inputs.get('Detail').default_value = 8.0;
  nt.links.new(tc.outputs.get('Object'), micro.inputs.get('Vector'));

  const bump = nt.nodes.new('ShaderNodeBump');
  bump.inputs.get('Strength').default_value = 0.12;
  bump.inputs.get('Distance').default_value = 0.00018;
  nt.links.new(micro.outputs.get('Fac'), bump.inputs.get('Height'));
  nt.links.new(bump.outputs.get('Normal'), bsdf.inputs.get('Normal'));

  return mat;
}

function makeNeutralBackdropMaterial() {
  const name = 'Mat_NeutralStudioWall';
  const existing = D.materials.get(name);
  if (existing) return existing;
  const mat = D.materials.new(name);
  mat.use_nodes = true;
  const bsdf = mat.node_tree.nodes.get('Principled BSDF');
  bsdf.inputs.get('Base Color').default_value = srgbToLinear('#171B1A');
  bsdf.inputs.get('Metallic').default_value = 0.0;
  bsdf.inputs.get('Roughness').default_value = 0.92;
  bsdf.inputs.get('Specular IOR Level').default_value = 0.08;
  return mat;
}

// ---------- Shot Builders ----------

function setupHeroDeskPortrait(rig, screenMats) {
  removeDuplicateIfExists('Twin');
  restoreBaseDeskMaterials(rig);
  setResolution(2400, 1500);

  setHierarchyHidden(rig.monitor.root, false);
  setHierarchyHidden(rig.keyboard.root, false);
  setHierarchyHidden(rig.mouse.root, false);

  assignMaterial(rig.phone.screen, screenMats.osakaPortrait);
  assignMaterial(rig.monitor.screen, screenMats.monitorDesktop);

  // Monitor & keyboard grounded cleanly on rear-right of desk
  setMonitorPose(rig, 0.15, 0.56, 0.228);
  rig.keyboard.root.location = [0.11, 0.22, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, -0.04];
  rig.mouse.root.location = [0.35, 0.20, 0.0];
  rig.mouse.root.rotation_euler = [0, 0, 0.09];

  // Foreground-left hero phone on tilted stand (~68 deg), angled ~20 deg inward for architectural 3/4 POV
  const px = -0.19;
  const py = -0.06;
  posePhoneOnTiltedStand(rig, px, py, {
    yawDeg: 20,
    tiltBackDeg: 22,
    landscape: false,
    showCable: true,
    cablePoints: [
      { co: [px + 0.038, py - 0.015, 0.0022] },
      { co: [px + 0.095, py - 0.042, 0.0018] },
      { co: [px + 0.180, py - 0.048, 0.0018] },
      { co: [px + 0.275, py - 0.095, 0.0018] },
      { co: [px + 0.345, py - 0.220, 0.0018] },
    ],
  });

  rig.env.desk.location = [0.04, 0.25, -0.016];
  rig.env.backdrop.location = [0.0, 0.15, 0.0];

  // Calibrated soft studio lighting for Standard view transform (zero clipping!)
  aimLight(rig.lights.overheadSoftbox, [0.02, -0.05, 0.90], [0.02, 0.20, 0.04], 15.0, [0.98, 0.98, 0.97], 1.30, 0.90);
  aimLight(rig.lights.rimKey, [-0.58, 0.18, 0.45], [-0.14, -0.04, 0.08], 16.0, [0.85, 0.95, 0.96], 0.65, 0.55);
  aimLight(rig.lights.fillRight, [0.76, -0.25, 0.48], [0.06, 0.16, 0.05], 8.5, [0.92, 0.96, 0.95], 0.95, 0.65);
  aimLight(rig.lights.screenSpill, [0.15, 0.50, 0.23], [0.12, 0.22, 0.01], 2.2, [0.65, 0.88, 0.78], 0.54, 0.30);
  aimLight(rig.lights.backdropWash, [0.05, 0.35, 0.85], [0.05, 0.96, 0.30], 9.0, [0.72, 0.92, 0.84], 2.2, 0.45);

  // Architectural 3/4 POV camera from front-left, showing full stand + USB-C plug + curved cable
  const camLoc = [-0.46, -0.60, 0.225];
  const camTarget = [-0.03, 0.08, 0.086];
  const phoneCenter = rig.phone.screen.matrix_world.to_translation();
  const focusDist = phoneCenter.sub(Vector(camLoc)).length;
  aimCamera(rig.camera, camLoc, camTarget, 42, {
    enabled: true,
    focusDistance: focusDist,
    fstop: 4.5,
  });

  return `${OUT_DIR}/hero-desk-portrait.png`;
}

function setupHeroDeskLandscape(rig, screenMats) {
  removeDuplicateIfExists('Twin');
  restoreBaseDeskMaterials(rig);
  setResolution(2400, 1500);

  setHierarchyHidden(rig.monitor.root, false);
  setHierarchyHidden(rig.keyboard.root, false);
  setHierarchyHidden(rig.mouse.root, false);

  assignMaterial(rig.phone.screen, screenMats.osakaLandscape);
  assignMaterial(rig.monitor.screen, screenMats.monitorDesktop);

  // Monitor & keyboard in soft-DOF mid/background
  setMonitorPose(rig, 0.12, 0.72, 0.225);
  rig.keyboard.root.location = [0.08, 0.39, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, -0.02];
  rig.mouse.root.location = [0.33, 0.37, 0.0];
  rig.mouse.root.rotation_euler = [0, 0, 0.08];

  // Low tabletop 3/4 hero: landscape phone rotated horizontally on tilted stand (~68 deg)
  const px = -0.04;
  const py = -0.02;
  posePhoneOnTiltedStand(rig, px, py, {
    yawDeg: 14,
    tiltBackDeg: 22,
    landscape: true,
    showCable: true,
    cablePoints: [
      { co: [px + 0.098, py + 0.015, 0.016] },
      { co: [px + 0.116, py + 0.002, 0.0040] },
      { co: [px + 0.152, py - 0.030, 0.0018] },
      { co: [px + 0.220, py - 0.088, 0.0018] },
      { co: [px + 0.305, py - 0.185, 0.0018] },
    ],
  });

  rig.env.desk.location = [0.04, 0.32, -0.016];
  rig.env.backdrop.location = [0.0, 0.24, 0.0];

  aimLight(rig.lights.overheadSoftbox, [-0.02, -0.08, 0.76], [0.0, 0.12, 0.04], 15.0, [0.98, 0.98, 0.97], 1.15, 0.85);
  aimLight(rig.lights.rimKey, [-0.52, 0.24, 0.38], [-0.04, 0.0, 0.06], 18.0, [0.85, 0.95, 0.96], 0.60, 0.50);
  aimLight(rig.lights.fillRight, [0.65, -0.22, 0.40], [0.04, 0.06, 0.05], 9.0, [0.92, 0.96, 0.95], 0.85, 0.55);
  aimLight(rig.lights.screenSpill, [0.12, 0.66, 0.22], [0.08, 0.38, 0.01], 1.8, [0.65, 0.88, 0.78], 0.54, 0.30);
  aimLight(rig.lights.backdropWash, [0.0, 0.45, 0.85], [0.0, 1.05, 0.28], 8.5, [0.72, 0.92, 0.84], 2.2, 0.45);

  // Low tabletop 3/4 camera focused on horizontal PhoneScreen + right-edge USB-C plug
  const camLoc = [-0.20, -0.48, 0.145];
  const camTarget = [0.018, 0.05, 0.068];
  const phoneCenter = rig.phone.screen.matrix_world.to_translation();
  const focusDist = phoneCenter.sub(Vector(camLoc)).length;
  aimCamera(rig.camera, camLoc, camTarget, 48, {
    enabled: true,
    focusDistance: focusDist,
    fstop: 6.3,
  });

  return `${OUT_DIR}/hero-desk-landscape.png`;
}

function setupShowcaseDualMode(rig, screenMats) {
  removeDuplicateIfExists('Twin');
  setResolution(2400, 1350);

  // Clean studio pair without monitor/keyboard/cable clutter
  setHierarchyHidden(rig.monitor.root, true);
  setHierarchyHidden(rig.keyboard.root, true);
  setHierarchyHidden(rig.mouse.root, true);

  // Calm neutral architectural matte slate/stone surface
  rig.env.desk.data.materials[0] = makeNeutralSlateMaterial();
  rig.env.backdrop.data.materials[0] = makeNeutralBackdropMaterial();
  rig.env.desk.location = [0.0, 0.18, -0.016];
  rig.env.backdrop.location = [0.0, 0.02, 0.0];

  // Left phone: osaka-jade
  assignMaterial(rig.phone.screen, screenMats.osakaPortrait);
  posePhoneOnTiltedStand(rig, -0.072, 0.0, {
    yawDeg: 14,
    tiltBackDeg: 22,
    landscape: false,
    showCable: false,
  });

  // Right phone: duplicate phone + stand for flexoki-light at complementary angle
  const standDup = duplicateHierarchy(rig.stand.root, 'Twin', rig.collections.props);
  const phoneDup = duplicateHierarchy(rig.phone.root, 'Twin', rig.collections.props);
  const screenDup = phoneDup.map.get('PhoneScreen');
  assignMaterial(screenDup, screenMats.flexokiPortrait);

  // Position twin stand & phone at (+0.072, 0.0) angled -14 deg inward
  const yawRad = (-14 * Math.PI) / 180;
  const tiltRad = (-22 * Math.PI) / 180;
  standDup.root.location = [0.072, 0.0, 0];
  standDup.root.rotation_euler = [0, 0, yawRad];

  const pivotDup = standDup.map.get('StandCradlePivot');
  pivotDup.rotation_euler = [tiltRad, 0, 0];
  C.view_layer.update();

  const phoneLocalInPivot = Vector([0, -0.004, rig.phone.outerH / 2]);
  const phoneWorldLoc = pivotDup.matrix_world.matmul(phoneLocalInPivot);
  phoneDup.root.location = [phoneWorldLoc.x, phoneWorldLoc.y, phoneWorldLoc.z];
  phoneDup.root.rotation_euler = eulerArray(
    Matrix.Rotation(yawRad, 4, 'Z').matmul(Matrix.Rotation(tiltRad, 4, 'X'))
  );

  setQuadUvs(screenDup, PORTRAIT_UVS);
  C.view_layer.update();

  // Balanced neutral architectural studio lighting (clean contact shadows, subtle rim on titanium rails)
  aimLight(rig.lights.overheadSoftbox, [0.0, -0.14, 0.88], [0.0, 0.04, 0.04], 18.0, [0.99, 0.99, 0.98], 1.25, 0.85);
  aimLight(rig.lights.rimKey, [-0.55, 0.30, 0.48], [-0.04, 0.0, 0.08], 16.0, [0.95, 0.97, 1.0], 0.65, 0.55);
  aimLight(rig.lights.fillRight, [0.55, 0.28, 0.48], [0.04, 0.0, 0.08], 15.0, [0.98, 0.97, 0.95], 0.65, 0.55);
  aimLight(rig.lights.screenSpill, [0.0, -0.40, 0.20], [0.0, 0.0, 0.08], 0.0, [1.0, 1.0, 1.0], 0.4, 0.4);
  aimLight(rig.lights.backdropWash, [0.0, 0.20, 0.78], [0.0, 0.92, 0.24], 9.0, [0.94, 0.96, 0.96], 2.2, 0.45);

  const camLoc = [0.0, -0.58, 0.165];
  const camTarget = [0.0, 0.0, 0.076];
  aimCamera(rig.camera, camLoc, camTarget, 48, {
    enabled: true,
    focusDistance: 0.58,
    fstop: 5.6,
  });

  return `${OUT_DIR}/showcase-dual-mode.png`;
}

function setupSocialPlate(rig, screenMats, width, height, filename) {
  removeDuplicateIfExists('Twin');
  restoreBaseDeskMaterials(rig);
  setResolution(width, height);

  // Calm right-weighted dark #111C18-harmonizing studio plate:
  // Phone + stand + curved USB-C cable on right third; quiet dark architectural negative space on left.
  setHierarchyHidden(rig.monitor.root, true);
  setHierarchyHidden(rig.keyboard.root, true);
  setHierarchyHidden(rig.mouse.root, true);

  assignMaterial(rig.phone.screen, screenMats.osakaPortrait);

  const px = 0.092;
  const py = 0.02;
  posePhoneOnTiltedStand(rig, px, py, {
    yawDeg: -18,
    tiltBackDeg: 20,
    landscape: false,
    showCable: true,
    cablePoints: [
      { co: [px + 0.014, py - 0.036, 0.0022] },
      { co: [px + 0.056, py - 0.068, 0.0018] },
      { co: [px + 0.118, py - 0.095, 0.0018] },
      { co: [px + 0.195, py - 0.125, 0.0018] },
    ],
  });

  rig.env.desk.location = [0.0, 0.15, -0.016];
  rig.env.backdrop.location = [0.0, -0.08, 0.0];

  // Controlled right-weighted lighting so left side stays deep, calm #111C18 for crisp typography
  aimLight(rig.lights.overheadSoftbox, [0.24, -0.08, 0.72], [0.14, 0.02, 0.06], 7.5, [0.88, 0.98, 0.93], 0.56, 0.48);
  aimLight(rig.lights.rimKey, [-0.14, 0.26, 0.42], [0.09, 0.02, 0.09], 13.5, [0.72, 0.93, 0.85], 0.42, 0.45);
  aimLight(rig.lights.fillRight, [0.54, -0.18, 0.38], [0.11, 0.02, 0.06], 7.0, [0.85, 0.94, 0.90], 0.58, 0.44);
  aimLight(rig.lights.screenSpill, [0.0, 0.0, 0.2], [0.0, 0.0, 0.0], 0.0, [1, 1, 1], 0.2, 0.2);
  aimLight(rig.lights.backdropWash, [0.22, 0.18, 0.65], [0.14, 0.88, 0.22], 3.8, [0.58, 0.88, 0.76], 1.2, 0.36);

  // Target shifted left so FULL phone + stand + cable sit cleanly inside right ~36% with generous margin
  const camLoc = [-0.07, -0.58, 0.165];
  const camTarget = [-0.048, 0.02, 0.078];
  const phoneCenter = rig.phone.screen.matrix_world.to_translation();
  const focusDist = phoneCenter.sub(Vector(camLoc)).length;
  aimCamera(rig.camera, camLoc, camTarget, 42, {
    enabled: true,
    focusDistance: focusDist,
    fstop: 5.6,
  });

  return `${PREVIEW_DIR}/${filename}`;
}

// ---------- Main Execution ----------

const samples = params.samples ?? 128;
const percentage = params.percentage ?? 100;
const onlyShots = params.onlyShots ?? null; // e.g. ['hero-desk-portrait']
const previewOnly = params.previewOnly ?? false;
const reuseRig = params.reuseRig ?? false;

let rig;
if (reuseRig && D.objects.get('PhoneScreen') && D.objects.get('MonitorScreen')) {
  rig = getRigRefs();
} else {
  rig = await buildDeskRig({ samples });
}

configureCalibratedCyclesOptix(samples);

const screenMats = {
  osakaPortrait: makeScreenImageMaterial('Mat_Screen_OsakaPortrait', TEX_PATHS.osakaPortrait, 1.0, 0.03, 0.15),
  flexokiPortrait: makeScreenImageMaterial('Mat_Screen_FlexokiPortrait', TEX_PATHS.flexokiPortrait, 0.96, 0.02, 0.16),
  osakaLandscape: makeScreenImageMaterial('Mat_Screen_OsakaLandscape', TEX_PATHS.osakaLandscape, 1.0, 0.03, 0.15),
  monitorDesktop: makeScreenImageMaterial('Mat_Screen_MonitorDesktop', TEX_PATHS.monitorDesktop, 0.72, 0.08, 0.25),
};

const shots = [
  { id: 'hero-desk-portrait', run: () => setupHeroDeskPortrait(rig, screenMats) },
  { id: 'hero-desk-landscape', run: () => setupHeroDeskLandscape(rig, screenMats) },
  { id: 'showcase-dual-mode', run: () => setupShowcaseDualMode(rig, screenMats) },
  { id: 'social-github-plate', run: () => setupSocialPlate(rig, screenMats, 1280, 640, 'plate-github-social.png') },
  { id: 'social-play-plate', run: () => setupSocialPlate(rig, screenMats, 1024, 500, 'plate-play-feature.png') },
];

const results = [];
for (const shot of shots) {
  if (onlyShots && !onlyShots.includes(shot.id)) continue;
  let outPath = shot.run();
  if (previewOnly && outPath.startsWith(OUT_DIR)) {
    outPath = outPath.replace(OUT_DIR, PREVIEW_DIR);
  }
  C.scene.render.resolution_percentage = percentage;
  const t0 = Date.now();
  const rendered = await ba.render.frame({ path: outPath, device: 'GPU', attach: 'none' });
  results.push({
    id: shot.id,
    path: outPath,
    width: rendered.width,
    height: rendered.height,
    device: rendered.device,
    samples: rendered.samples,
    elapsed_ms: Date.now() - t0,
    mean_luma: rendered.stats?.mean_luma,
    clipped_pct: rendered.stats?.clipped_pct,
    is_blank: rendered.stats?.is_blank,
  });
}

return { samples, percentage, results };
