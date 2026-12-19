import bpy from 'bpy';
import { Vector } from 'mathutils';
import {
  DIMENSIONS,
  buildDeskRig,
  getRigRefs,
  configureCyclesOptix,
  setMonitorPose,
  setPhonePortraitOnStand,
  setPhoneLandscapeOnStand,
  setPhoneFlatOnDesk,
  setHierarchyHidden,
  projectScreenRect,
  projectWorldPoint,
} from './desk_rig.js';

const RES_X = 1920;
const RES_Y = 1080;
const DEFAULT_OUT_DIR = '/home/marvin/codes/omamic/media/baku/plates';

function aimCamera(camObj, location, target, lens = 50, shiftX = 0, shiftY = 0) {
  camObj.location = location;
  camObj.rotation_euler = Vector(target)
    .sub(Vector(location))
    .to_track_quat('-Z', 'Y')
    .to_euler();
  camObj.data.lens = lens;
  camObj.data.sensor_width = 36;
  camObj.data.sensor_fit = 'HORIZONTAL';
  camObj.data.shift_x = shiftX;
  camObj.data.shift_y = shiftY;
  camObj.data.dof.use_dof = false;
  C.view_layer.update();
}

function setOrthoFrontCamera(camObj, location, lens, shiftX, shiftY, dof = null) {
  // Strictly parallel to +Y so any plane in XZ projects with ZERO keystone error.
  camObj.location = location;
  camObj.rotation_euler = [Math.PI / 2, 0, 0];
  camObj.data.lens = lens;
  camObj.data.sensor_width = 36;
  camObj.data.sensor_fit = 'HORIZONTAL';
  camObj.data.shift_x = shiftX;
  camObj.data.shift_y = shiftY;
  if (dof && dof.enabled) {
    camObj.data.dof.use_dof = true;
    camObj.data.dof.focus_distance = dof.focusDistance;
    camObj.data.dof.aperture_fstop = dof.fstop;
  } else {
    camObj.data.dof.use_dof = false;
  }
  C.view_layer.update();
}

function solveTwoPlaneCamera({
  lens,
  phoneScreenW,
  monitorScreenW,
  phoneCenterX,
  phoneCenterY,
  monitorCenterX,
  monitorCenterY,
  phoneWorldX,
  phoneWorldZ,
  monitorWorldZ,
  cameraY = 0.0,
}) {
  const K = (lens / 36) * RES_X;
  const ppmPhone = phoneScreenW / DIMENSIONS.phoneScreenW;
  const ppmMon = monitorScreenW / DIMENSIONS.monitorScreenW;

  const dYp = K / ppmPhone;
  const dYm = K / ppmMon;

  const phoneWorldY = cameraY + dYp;
  const monitorWorldY = cameraY + dYm;

  // Solve camera Zc so phone and monitor centers hit target Y pixel coordinates
  const Zc =
    (phoneCenterY - monitorCenterY + ppmPhone * phoneWorldZ - ppmMon * monitorWorldZ) /
    (ppmPhone - ppmMon);

  // Solve shift_y so monitor center hits monitorCenterY (identical for phone by construction)
  const shiftY = (monitorCenterY - RES_Y / 2 + ppmMon * (monitorWorldZ - Zc)) / RES_X;

  // Solve camera Xc so phone center hits phoneCenterX
  const Xc = phoneWorldX - ((phoneCenterX - RES_X / 2) / ppmPhone);

  // Solve monitor X so monitor center hits monitorCenterX
  const monitorWorldX = Xc + ((monitorCenterX - RES_X / 2) / ppmMon);

  return {
    cameraLoc: [Xc, cameraY, Zc],
    lens,
    shiftX: 0,
    shiftY,
    phonePos: [phoneWorldX, phoneWorldY],
    monitorPos: [monitorWorldX, monitorWorldY, monitorWorldZ],
    dYp,
    dYm,
  };
}

function solveSinglePlaneCamera({
  lens,
  screenWorldW,
  targetPixelW,
  targetCenterX,
  targetCenterY,
  planeWorldX,
  planeWorldY,
  planeWorldZ,
  cameraZ,
}) {
  const K = (lens / 36) * RES_X;
  const ppm = targetPixelW / screenWorldW;
  const dY = K / ppm;
  const cameraY = planeWorldY - dY;
  const cameraX = planeWorldX - ((targetCenterX - RES_X / 2) / ppm);
  const shiftY = (targetCenterY - RES_Y / 2 + ppm * (planeWorldZ - cameraZ)) / RES_X;

  return {
    cameraLoc: [cameraX, cameraY, cameraZ],
    lens,
    shiftX: 0,
    shiftY,
    dY,
  };
}

function setLightEnergy(rig, overrides) {
  for (const [key, energy] of Object.entries(overrides)) {
    if (rig.lights[key]) {
      rig.lights[key].data.energy = energy;
    }
  }
}

function aimLight(lightObj, location, target) {
  if (!lightObj) return;
  lightObj.location = location;
  lightObj.rotation_euler = Vector(target)
    .sub(Vector(location))
    .to_track_quat('-Z', 'Y')
    .to_euler();
}

function resetRigVisibilityAndExposure(rig) {
  setHierarchyHidden(rig.monitor.root, false);
  setHierarchyHidden(rig.keyboard.root, false);
  setHierarchyHidden(rig.mouse.root, false);
  setHierarchyHidden(rig.phone.root, false);
  setHierarchyHidden(rig.stand.root, false);
  setHierarchyHidden(rig.usbPlug.root, false);
  const cable = D.objects.get('BraidedCable');
  if (cable) {
    cable.hide_render = false;
    cable.hide_viewport = false;
  }

  // Restore baseline studio lighting
  setLightEnergy(rig, {
    overheadSoftbox: 20.0,
    rimKey: 26.0,
    fillRight: 11.0,
    screenSpill: 4.5,
    backdropWash: 15.0,
  });
  C.scene.view_settings.exposure = -0.10;
}

function projectCableSamples(camObj, worldPts) {
  return worldPts.map((p) => {
    const pr = projectWorldPoint(camObj, p);
    return { x: Number(pr.x.toFixed(2)), y: Number(pr.y.toFixed(2)) };
  });
}

function applyPlate1(rig) {
  // Primary two-plane POV composition:
  // Upright phone foreground-left (~296x656 px), monitor upper-right (~1070x602 px),
  // 75% keyboard + mouse grounded cleanly below monitor, dark top-left margin (y < 190).
  resetRigVisibilityAndExposure(rig);

  const phoneZ = rig.stand.cradleZ + rig.phone.outerH / 2; // ~0.1005
  const monitorZ = 0.205; // 50.5 mm clearance under bezel (above 35mm keyboard)
  const solved = solveTwoPlaneCamera({
    lens: 50,
    phoneScreenW: 296,
    monitorScreenW: 1070,
    phoneCenterX: 280,
    phoneCenterY: 590,
    monitorCenterX: 1210,
    monitorCenterY: 382,
    phoneWorldX: -0.22,
    phoneWorldZ: phoneZ,
    monitorWorldZ: monitorZ,
    cameraY: 0.0,
  });

  setMonitorPose(rig, solved.monitorPos[0], solved.monitorPos[1], solved.monitorPos[2]);

  // Center keyboard slightly left of monitor center so mouse sits cleanly on right
  const kbX = solved.monitorPos[0] - 0.032;
  const kbY = solved.monitorPos[1] - 0.245;
  rig.keyboard.root.location = [kbX, kbY, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, 0];

  rig.mouse.root.location = [kbX + 0.232, kbY - 0.008, 0.0];
  rig.mouse.root.rotation_euler = [0, 0, 0.06];

  const px = solved.phonePos[0];
  const py = solved.phonePos[1];
  const cablePts = [
    { co: [px + 0.036, py - 0.018, 0.0024] },
    { co: [px + 0.078, py - 0.055, 0.0018] },
    { co: [px + 0.145, py - 0.140, 0.0018] },
    { co: [px + 0.195, py - 0.300, 0.0018] },
  ];
  const phoneInfo = setPhonePortraitOnStand(rig, px, py, cablePts);

  // Move studio lights relative to plate depth for crisp chamfer highlights and balanced slate
  aimLight(rig.lights.overheadSoftbox, [solved.monitorPos[0] - 0.10, py + 0.30, 0.92], [solved.monitorPos[0] - 0.08, py + 0.45, 0.08]);
  aimLight(rig.lights.rimKey, [px - 0.38, py - 0.32, 0.44], [px + 0.05, py + 0.05, 0.06]);
  aimLight(rig.lights.fillRight, [solved.monitorPos[0] + 0.65, py + 0.10, 0.56], [solved.monitorPos[0] - 0.05, py + 0.45, 0.10]);
  aimLight(rig.lights.backdropWash, [solved.monitorPos[0] - 0.08, solved.monitorPos[1] - 0.18, 0.92], [solved.monitorPos[0] - 0.08, solved.monitorPos[1] + 0.45, 0.28]);

  // Make sure desk & backdrop span behind the monitor at its Y
  rig.env.desk.location = [solved.monitorPos[0] - 0.12, py + 0.40, -0.016];
  rig.env.backdrop.location = [0.0, solved.monitorPos[1] - 0.56, 0.0];

  setOrthoFrontCamera(rig.camera, solved.cameraLoc, solved.lens, solved.shiftX, solved.shiftY);

  const phoneProj = projectScreenRect(rig.camera, rig.phone.screen, DIMENSIONS.phoneScreenCornerR);
  const monProj = projectScreenRect(rig.camera, rig.monitor.screen, 0.0008);
  const usbPt = projectWorldPoint(rig.camera, phoneInfo.usbPortWorld);

  return {
    name: 'plate-desk-pov',
    filename: 'plate-desk-pov.png',
    interactive: true,
    solved,
    phoneProj,
    monProj,
    usbAnchor: { x: Number(usbPt.x.toFixed(2)), y: Number(usbPt.y.toFixed(2)) },
    cablePath: projectCableSamples(rig.camera, [
      phoneInfo.usbPortWorld,
      [phoneInfo.exitWorld.x, phoneInfo.exitWorld.y, phoneInfo.exitWorld.z],
      ...cablePts.map((p) => p.co),
    ]),
  };
}

function applyPlate2(rig) {
  // Tighter tactile framing spotlighting upright phone on stand (left-center, ~318px wide),
  // prominent right-angle USB-C plug + braided IEM cable curving across desk toward viewer,
  // desktop monitor visible on right/background (~1010px wide).
  resetRigVisibilityAndExposure(rig);

  const phoneZ = rig.stand.cradleZ + rig.phone.outerH / 2;
  const monitorZ = 0.205;
  const solved = solveTwoPlaneCamera({
    lens: 50,
    phoneScreenW: 318,
    monitorScreenW: 1010,
    phoneCenterX: 330,
    phoneCenterY: 575,
    monitorCenterX: 1275,
    monitorCenterY: 382,
    phoneWorldX: -0.22,
    phoneWorldZ: phoneZ,
    monitorWorldZ: monitorZ,
    cameraY: 0.0,
  });

  setMonitorPose(rig, solved.monitorPos[0], solved.monitorPos[1], solved.monitorPos[2]);

  const kbX = solved.monitorPos[0] - 0.045;
  const kbY = solved.monitorPos[1] - 0.245;
  rig.keyboard.root.location = [kbX, kbY, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, 0];

  rig.mouse.root.location = [kbX + 0.218, kbY - 0.008, 0.0];
  rig.mouse.root.rotation_euler = [0, 0, 0.06];

  const px = solved.phonePos[0];
  const py = solved.phonePos[1];
  // Expressive sweeping IEM braided cable arcing out from right-angle USB-C plug visibly across the desk
  const cablePts = [
    { co: [px + 0.040, py + 0.014, 0.0028] },
    { co: [px + 0.112, py + 0.055, 0.0018] },
    { co: [px + 0.215, py + 0.042, 0.0018] },
    { co: [px + 0.295, py - 0.020, 0.0018] },
    { co: [px + 0.355, py - 0.150, 0.0018] },
  ];
  const phoneInfo = setPhonePortraitOnStand(rig, px, py, cablePts);

  // Sculpted rim lighting emphasizing braided weave & titanium chamfer + subtle warm key on cable
  setLightEnergy(rig, {
    overheadSoftbox: 22.0,
    rimKey: 28.0,
    fillRight: 12.0,
    screenSpill: 4.5,
    backdropWash: 15.0,
  });
  aimLight(rig.lights.overheadSoftbox, [px + 0.22, py - 0.02, 0.80], [px + 0.18, py + 0.18, 0.05]);
  aimLight(rig.lights.rimKey, [px - 0.34, py - 0.28, 0.42], [px + 0.12, py + 0.04, 0.05]);
  aimLight(rig.lights.fillRight, [px + 0.72, py - 0.12, 0.52], [px + 0.20, py + 0.20, 0.08]);
  aimLight(rig.lights.backdropWash, [solved.monitorPos[0] - 0.08, solved.monitorPos[1] - 0.18, 0.92], [solved.monitorPos[0] - 0.08, solved.monitorPos[1] + 0.45, 0.28]);

  rig.env.desk.location = [solved.monitorPos[0] - 0.12, py + 0.42, -0.016];
  rig.env.backdrop.location = [0.0, solved.monitorPos[1] - 0.56, 0.0];

  setOrthoFrontCamera(rig.camera, solved.cameraLoc, solved.lens, solved.shiftX, solved.shiftY);

  const phoneProj = projectScreenRect(rig.camera, rig.phone.screen, DIMENSIONS.phoneScreenCornerR);
  const monProj = projectScreenRect(rig.camera, rig.monitor.screen, 0.0008);
  const usbPt = projectWorldPoint(rig.camera, phoneInfo.usbPortWorld);

  return {
    name: 'plate-pc-audio-iem',
    filename: 'plate-pc-audio-iem.png',
    interactive: true,
    solved,
    phoneProj,
    monProj,
    usbAnchor: { x: Number(usbPt.x.toFixed(2)), y: Number(usbPt.y.toFixed(2)) },
    cablePath: projectCableSamples(rig.camera, [
      phoneInfo.usbPortWorld,
      [phoneInfo.exitWorld.x, phoneInfo.exitWorld.y, phoneInfo.exitWorld.z],
      ...cablePts.map((p) => p.co),
    ]),
  };
}

function applyPlate3(rig) {
  // Centered tabletop framing of phone rotated 90 deg horizontally on the desk stand.
  // PhoneScreen centered (~1010x456 px, exact 2392:1080 ratio), right-angle USB-C plug
  // + braided IEM cable curving cleanly from right port onto desk, soft DOF background.
  resetRigVisibilityAndExposure(rig);

  const px = 0.0;
  const py = 0.42;
  const phoneZ = rig.stand.cradleZ + rig.phone.outerW / 2; // 0.0592

  // Background monitor & keyboard silhouette softly behind phone
  setMonitorPose(rig, 0.02, 1.46, 0.225);
  rig.keyboard.root.location = [-0.04, 1.15, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, 0];
  rig.mouse.root.location = [0.22, 1.13, 0.0];
  rig.mouse.root.rotation_euler = [0, 0, 0.08];

  const cablePts = [
    { co: [px + 0.092, py + 0.002, 0.026] },
    { co: [px + 0.106, py - 0.008, 0.0065] },
    { co: [px + 0.132, py - 0.032, 0.0018] },
    { co: [px + 0.172, py - 0.082, 0.0018] },
    { co: [px + 0.215, py - 0.185, 0.0018] },
  ];
  const phoneInfo = setPhoneLandscapeOnStand(rig, px, py, cablePts);

  const solved = solveSinglePlaneCamera({
    lens: 50,
    screenWorldW: DIMENSIONS.phoneScreenH, // horizontal width when rotated 90 deg
    targetPixelW: 1010,
    targetCenterX: 930, // slightly left of center to balance USB-C plug & cable on right
    targetCenterY: 500,
    planeWorldX: px,
    planeWorldY: py,
    planeWorldZ: phoneZ,
    cameraZ: 0.155,
  });

  // Slightly moodier studio framing so landscape phone gleams cleanly against dark DOF backdrop
  setLightEnergy(rig, {
    overheadSoftbox: 22.0,
    rimKey: 30.0,
    fillRight: 14.0,
    screenSpill: 2.6,
    backdropWash: 12.0,
  });
  aimLight(rig.lights.overheadSoftbox, [0.02, py - 0.10, 0.65], [0.0, py + 0.05, 0.04]);
  aimLight(rig.lights.rimKey, [-0.46, py + 0.28, 0.42], [0.05, py, 0.05]);
  aimLight(rig.lights.fillRight, [0.52, py - 0.16, 0.36], [0.08, py, 0.05]);
  aimLight(rig.lights.backdropWash, [0.0, 1.25, 0.85], [0.0, 1.95, 0.25]);

  rig.env.desk.location = [0.0, 0.80, -0.016];
  rig.env.backdrop.location = [0.0, 0.90, 0.0];

  setOrthoFrontCamera(rig.camera, solved.cameraLoc, solved.lens, solved.shiftX, solved.shiftY, {
    enabled: true,
    focusDistance: solved.dY,
    fstop: 2.8,
  });

  const phoneProj = projectScreenRect(rig.camera, rig.phone.screen, DIMENSIONS.phoneScreenCornerR);
  const usbPt = projectWorldPoint(rig.camera, phoneInfo.usbPortWorld);

  return {
    name: 'plate-landscape-stand',
    filename: 'plate-landscape-stand.png',
    interactive: true,
    solved,
    phoneProj,
    monProj: null,
    usbAnchor: { x: Number(usbPt.x.toFixed(2)), y: Number(usbPt.y.toFixed(2)) },
    cablePath: projectCableSamples(rig.camera, [
      phoneInfo.usbPortWorld,
      [phoneInfo.exitWorld.x, phoneInfo.exitWorld.y, phoneInfo.exitWorld.z],
      ...cablePts.map((p) => p.co),
    ]),
  };
}

function applyPlate4(rig) {
  // Calm, moody, low-key 3/4 architectural silhouette of phone resting flat beside
  // matte 75% keyboard on dark slate desk, generous negative space upper/center frame.
  resetRigVisibilityAndExposure(rig);

  // Hide monitor, mouse, stand, plug, and cable recursively for pure architectural silhouette calm
  setHierarchyHidden(rig.monitor.root, true);
  setHierarchyHidden(rig.mouse.root, true);
  setPhoneFlatOnDesk(rig, -0.175, 0.095, 0.18, true);

  rig.keyboard.root.location = [0.065, 0.10, 0.0];
  rig.keyboard.root.rotation_euler = [0, 0, -0.05];

  rig.env.desk.location = [0.0, 0.15, -0.016];
  rig.env.backdrop.location = [0.0, 0.0, 0.0];

  // Low-key architectural lighting: soft overhead key + sculpted grazing rim, calm dark upper frame
  setLightEnergy(rig, {
    overheadSoftbox: 12.0,
    rimKey: 22.0,
    fillRight: 5.5,
    screenSpill: 0.0,
    backdropWash: 10.0,
  });
  aimLight(rig.lights.overheadSoftbox, [-0.04, 0.02, 0.76], [-0.02, 0.10, 0.02]);
  aimLight(rig.lights.rimKey, [-0.36, 0.44, 0.44], [-0.04, 0.08, 0.02]);
  aimLight(rig.lights.fillRight, [0.62, -0.28, 0.42], [0.02, 0.10, 0.02]);
  aimLight(rig.lights.backdropWash, [0.0, 0.20, 0.78], [0.0, 0.96, 0.24]);

  C.scene.view_settings.exposure = -0.10;

  // Low 3/4 camera targeting above keyboard/phone so objects rest cleanly in lower third
  aimCamera(
    rig.camera,
    [-0.24, -0.78, 0.25],
    [-0.02, 0.13, 0.145],
    50,
    0.0,
    0.0
  );

  return {
    name: 'plate-endcard-silhouette',
    filename: 'plate-endcard-silhouette.png',
    interactive: false,
  };
}

// ---------- Main Orchestration ----------

const mode = params.mode ?? 'cycles'; // 'workbench' | 'cycles'
const samples = params.samples ?? 128;
const outDir = params.outDir ?? DEFAULT_OUT_DIR;
const onlyPlates = params.onlyPlates ?? null;
const reuseRig = params.reuseRig ?? false;

let rig;
if (reuseRig && D.objects.get('PhoneScreen') && D.objects.get('MonitorScreen')) {
  rig = getRigRefs();
  configureCyclesOptix(samples);
} else {
  rig = await buildDeskRig({ samples });
  await ba.snapshot.save({ name: 'base_desk_rig' });
}

const plateBuilders = [
  applyPlate1,
  applyPlate2,
  applyPlate3,
  applyPlate4,
];

const platesJson = {
  resolution: { width: RES_X, height: RES_Y },
  phoneAspect: Number((1080 / 2392).toFixed(8)),
  monitorAspect: Number((16 / 9).toFixed(8)),
  engine: mode === 'workbench' ? 'WORKBENCH' : 'CYCLES_OPTIX',
  samples: mode === 'workbench' ? 0 : samples,
  plates: {},
};

const reports = [];

for (const fn of plateBuilders) {
  const info = fn(rig);
  if (onlyPlates && !onlyPlates.includes(info.name)) {
    continue;
  }

  // Assert zero-keystone invariant on every interactive screen rectangle!
  if (info.interactive) {
    if (info.phoneProj && info.phoneProj.maxKeystonePx >= 0.5) {
      throw new Error(
        `KEYSTONE_FAIL on ${info.name} PhoneScreen: ${info.phoneProj.maxKeystonePx.toFixed(4)} px >= 0.5 px`
      );
    }
    if (info.monProj && info.monProj.maxKeystonePx >= 0.5) {
      throw new Error(
        `KEYSTONE_FAIL on ${info.name} MonitorScreen: ${info.monProj.maxKeystonePx.toFixed(4)} px >= 0.5 px`
      );
    }
  }

  const plateEntry = {
    file: info.filename,
  };
  if (info.phoneProj) {
    plateEntry.phoneScreen = info.phoneProj.rect;
    plateEntry.phoneKeystonePx = Number(info.phoneProj.maxKeystonePx.toFixed(5));
  }
  if (info.monProj) {
    plateEntry.monitorScreen = info.monProj.rect;
    plateEntry.monitorKeystonePx = Number(info.monProj.maxKeystonePx.toFixed(5));
  }
  if (info.name === 'plate-pc-audio-iem') {
    plateEntry.cableAnchor = info.usbAnchor;
    plateEntry.cablePath = info.cablePath;
  } else if (info.usbAnchor) {
    plateEntry.cableAnchor = info.usbAnchor;
  }
  platesJson.plates[info.name] = plateEntry;

  const outPath = `${outDir}/${info.filename}`;
  const t0 = Date.now();
  const renderOpts =
    mode === 'workbench'
      ? { path: outPath, preset: 'workbench', attach: 'none' }
      : { path: outPath, device: 'GPU', attach: 'none' };

  const rendered = await ba.render.frame(renderOpts);
  const elapsedMs = Date.now() - t0;

  reports.push({
    name: info.name,
    path: outPath,
    elapsed_ms: elapsedMs,
    device: rendered.device ?? mode,
    mean_luma: rendered.stats?.mean_luma ?? null,
    blank: rendered.stats?.is_blank ?? null,
    phoneKeystonePx: info.phoneProj?.maxKeystonePx ?? null,
    monitorKeystonePx: info.monProj?.maxKeystonePx ?? null,
    phoneRect: info.phoneProj?.rect ?? null,
    monitorRect: info.monProj?.rect ?? null,
    cableAnchor: info.usbAnchor ?? null,
  });
}

// Persist plates.json only when running full plate set or when requested
if (!onlyPlates || params.writeJson) {
  fs.write('plates/plates.json', JSON.stringify(platesJson, null, 2) + '\n');
}

return {
  mode,
  samples,
  reports,
  platesJson,
};
