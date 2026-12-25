(function () {
  'use strict';

  var DENOISERS = ['Off', 'RNNoise', 'DFN3'];
  var EQ_PRESETS = [
    { id: 'warm', label: 'Warm', short: 'EQ Warm', low: 3.5, mid: -1.0, high: 0.6 },
    { id: 'broadcast', label: 'Broadcast', short: 'EQ Broadcast', low: -2.6, mid: 2.6, high: 3.2 },
    { id: 'flat', label: 'Flat', short: 'EQ Flat', low: 0, mid: 0, high: 0 },
  ];
  var MODES = ['ai', 'gaming', 'streaming'];
  var TOUR_DURATION_MS = 7000;

  var AI_LINES = [
    'Refactor the QUIC reconnect loop to drop zero frames on wake and keep PipeWire locked at 48 kHz.',
    'Summarize the last three commits and draft the release notes for Linux, Windows, and Android.',
    'Verify the 100 percent magnetic detent on the PC Audio fader and run omamic doctor over USB.',
  ];

  var OS_CONFIG = {
    arch: {
      text:
        "echo -e '\\n[omamic]\\nServer = https://files.m4marvin.com/repo/x86_64\\nSigLevel = Optional TrustAll' \\\n" +
        '  | sudo tee -a /etc/pacman.conf\n' +
        'sudo pacman -Sy omamic-bin\n' +
        'systemctl --user enable --now omamic',
      hint: 'pacman repo · systemd user service',
    },
    linux: {
      text: 'curl -fsSL https://github.com/M4Marvin/omamic/releases/latest/download/install.sh | sh',
      hint: 'generic Linux installer script',
    },
    agent: {
      text: 'Open https://omamic.m4marvin.com/install.html, follow the Linux install instructions for omamic, start the systemd user service, and run `omamic doctor` to verify the setup.',
      hint: 'copy & paste into your coding agent',
    },
  };

  var reducedMotion =
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  var state = {
    micState: 'live', // 'off' | 'live' | 'muted'
    pcListening: true,
    pcVolume: 100, // 0..200
    denoiserIdx: 2, // 0=Off, 1=RNNoise, 2=DFN3
    eqIdx: 0, // 0=Warm, 1=Broadcast, 2=Flat
    mode: 'ai',
    autoTour: !reducedMotion,
    tourElapsedMs: 0,
    sessionSeconds: 14,
    lastTimerTick: performance.now(),
    currentEq: { low: 3.5, mid: -1.0, high: 0.6 },
    currentDb: -18.4,
    aiLineIdx: 0,
    aiCharIdx: 38,
    aiCharAccum: 0,
  };

  var HISTORY_LEN = 96;
  var scopeHistory = new Float32Array(HISTORY_LEN);
  for (var initIdx = 0; initIdx < HISTORY_LEN; initIdx++) {
    var seedPhase = initIdx * 0.24;
    var seedCadence = Math.max(0, Math.sin(seedPhase) * Math.sin(seedPhase * 2.1) + 0.3);
    scopeHistory[initIdx] = Math.max(-47, Math.min(-6, -42 + seedCadence * 28));
  }
  var scopeSampleAccum = 0;

  var WAVE_LEN = 128;
  var waveBuffer = new Float32Array(WAVE_LEN);

  function $(id) {
    return document.getElementById(id);
  }

  var els = {
    navThemeName: $('navThemeName'),
    phoneThemeName: $('phoneThemeName'),
    openThemePickerBtn: $('openThemePickerBtn'),
    heroThemeCueBtn: $('heroThemeCueBtn'),
    sectionOpenPickerBtn: $('sectionOpenPickerBtn'),
    footerThemeBtn: $('footerThemeBtn'),
    phoneThemePrev: $('phoneThemePrev'),
    phoneThemeNext: $('phoneThemeNext'),
    phoneThemePick: $('phoneThemePick'),
    inlineThemeStrip: $('inlineThemeStrip'),

    modeSegmented: $('modeSegmented'),
    stageLinkDot: $('stageLinkDot'),
    phoneHostDot: $('phoneHostDot'),
    tourToggle: $('tourToggle'),
    tourLabel: $('tourLabel'),
    tourTrack: $('tourTrack'),
    tourProgressBar: $('tourProgressBar'),
    prevModeBtn: $('prevModeBtn'),
    nextModeBtn: $('nextModeBtn'),

    micStatusPill: $('micStatusPill'),
    micStatusText: $('micStatusText'),
    micDbfs: $('micDbfs'),
    micTimer: $('micTimer'),
    denoiserBtn: $('denoiserBtn'),
    denoiserBtnLabel: $('denoiserBtnLabel'),
    eqBtn: $('eqBtn'),
    eqBtnLabel: $('eqBtnLabel'),
    micDeck: $('micDeck'),

    pcStatusPill: $('pcStatusPill'),
    pcStatusText: $('pcStatusText'),
    pcVolText: $('pcVolText'),
    pcFader: $('pcFader'),
    pcFaderFill: $('pcFaderFill'),
    pcFaderThumb: $('pcFaderThumb'),
    pcPadBtn: $('pcPadBtn'),

    txTrack: $('txTrack'),
    rxTrack: $('rxTrack'),

    monitorInputStatus: $('monitorInputStatus'),
    aiTranscript: $('aiTranscript'),
    aiCaret: $('aiCaret'),
    aiStateNote: $('aiStateNote'),
    aiDspNote: $('aiDspNote'),

    gameMicHud: $('gameMicHud'),
    gameMicHudText: $('gameMicHudText'),
    squadMarv: $('squadMarv'),
    squadMarvBadge: $('squadMarvBadge'),
    squadMarvMeter: $('squadMarvMeter'),

    streamPillText: $('streamPillText'),
    streamEqLabel: $('streamEqLabel'),
    streamSpecFooter: $('streamSpecFooter'),
    eqCurvePath: $('eqCurvePath'),
    eqCurveArea: $('eqCurveArea'),

    monitorRxStrip: $('monitorRxStrip'),
    monitorRxContext: $('monitorRxContext'),
    monitorRxText: $('monitorRxText'),
    rxGameThumb: $('rxGameThumb'),
    rxBars: document.querySelectorAll('#rxBars .rx-bar'),

    phoneCanvas: $('phoneScopeCanvas'),
    streamCanvas: $('streamWaveCanvas'),

    cliPanelCode: $('cliPanelCode'),
    cliPanelWindows: $('cliPanelWindows'),
    cliCmd: $('cliCmd'),
    cliHint: $('cliHint'),
    copyCliBtn: $('copyCliBtn'),
    winCmd: $('winCmd'),
    copyWinBtn: $('copyWinBtn'),
  };

  var phoneCtx = els.phoneCanvas ? els.phoneCanvas.getContext('2d') : null;
  var streamCtx = els.streamCanvas ? els.streamCanvas.getContext('2d') : null;
  var modeButtons = document.querySelectorAll('.seg-btn');
  var modePanels = document.querySelectorAll('.mode-panel');
  var streamDnButtons = document.querySelectorAll('.dn-pill');
  var osTabs = document.querySelectorAll('.os-tab');

  function getCssVar(name, fallback) {
    var val = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
    return val || fallback || '';
  }

  function hexToRgba(hex, alpha) {
    var clean = String(hex || '').replace('#', '').trim();
    if (clean.length === 3) {
      clean = clean[0] + clean[0] + clean[1] + clean[1] + clean[2] + clean[2];
    }
    if (clean.length !== 6) {
      return 'rgba(200, 200, 200, ' + alpha + ')';
    }
    var r = parseInt(clean.slice(0, 2), 16);
    var g = parseInt(clean.slice(2, 4), 16);
    var b = parseInt(clean.slice(4, 6), 16);
    if (isNaN(r) || isNaN(g) || isNaN(b)) {
      return 'rgba(200, 200, 200, ' + alpha + ')';
    }
    return 'rgba(' + r + ', ' + g + ', ' + b + ', ' + alpha + ')';
  }

  function themeApi() {
    return window.OmamicThemes || null;
  }

  function syncThemeLabels(themeDetail) {
    var api = themeApi();
    var theme = themeDetail;
    if (!theme && api) {
      var id = document.documentElement.dataset.theme || api.readTheme();
      theme = api.getTheme(id);
    }
    var name = theme && theme.name ? theme.name : 'Osaka Jade';
    if (els.navThemeName) els.navThemeName.textContent = name;
    if (els.phoneThemeName) els.phoneThemeName.textContent = name;
  }

  function spawnRipple(button, clientX, clientY) {
    if (!button || reducedMotion) return;
    var rect = button.getBoundingClientRect();
    var size = Math.max(rect.width, rect.height);
    var dot = document.createElement('span');
    dot.className = 'pad-ripple';
    dot.style.width = size + 'px';
    dot.style.height = size + 'px';
    var x = typeof clientX === 'number' && clientX > 0 ? clientX - rect.left : rect.width / 2;
    var y = typeof clientY === 'number' && clientY > 0 ? clientY - rect.top : rect.height / 2;
    dot.style.left = x - size / 2 + 'px';
    dot.style.top = y - size / 2 + 'px';
    button.appendChild(dot);
    window.setTimeout(function () {
      if (dot.parentNode) dot.parentNode.removeChild(dot);
    }, 190);
  }

  function setTourProgress(fraction) {
    if (!els.tourProgressBar) return;
    var clamped = Math.max(0, Math.min(1, fraction));
    els.tourProgressBar.style.transform = 'scaleX(' + clamped.toFixed(4) + ')';
  }

  function stopAutoTour() {
    if (!state.autoTour && state.tourElapsedMs === 0) return;
    state.autoTour = false;
    state.tourElapsedMs = 0;
    if (els.tourToggle) {
      els.tourToggle.classList.remove('auto-on');
      els.tourToggle.setAttribute('aria-pressed', 'false');
    }
    if (els.tourLabel) els.tourLabel.textContent = 'Manual';
    if (els.tourTrack) els.tourTrack.classList.remove('active');
    setTourProgress(0);
  }

  function syncTourUi() {
    if (els.tourToggle) {
      els.tourToggle.classList.toggle('auto-on', state.autoTour);
      els.tourToggle.setAttribute('aria-pressed', state.autoTour ? 'true' : 'false');
    }
    if (els.tourLabel) els.tourLabel.textContent = state.autoTour ? 'Auto' : 'Manual';
    if (els.tourTrack) els.tourTrack.classList.toggle('active', state.autoTour);
    if (!state.autoTour) setTourProgress(0);
  }

  function formatTimer(sec) {
    var h = String(Math.floor(sec / 3600)).padStart(2, '0');
    var m = String(Math.floor((sec % 3600) / 60)).padStart(2, '0');
    var s = String(sec % 60).padStart(2, '0');
    return h + ':' + m + ':' + s;
  }

  function svgIcon(inner) {
    return (
      '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" ' +
      'stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
      inner +
      '</svg>'
    );
  }

  var ICON_MIC =
    '<rect x="9" y="3" width="6" height="11" rx="3"/>' +
    '<path d="M5 11a7 7 0 0 0 14 0"/>' +
    '<path d="M12 18v3"/>';
  var ICON_MIC_OFF =
    '<line x1="3" y1="3" x2="21" y2="21"/>' +
    '<path d="M9 9v2a3 3 0 0 0 5.12 2.12"/>' +
    '<path d="M15 9.34V6a3 3 0 0 0-5.94-.6"/>' +
    '<path d="M17 16.95A7 7 0 0 1 5 11"/>' +
    '<path d="M12 18v3"/>';
  var ICON_SPEAKER =
    '<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/>' +
    '<path d="M16 9a5 5 0 0 1 0 6"/>' +
    '<path d="M19.364 18.364a9 9 0 0 0 0-12.728"/>';
  var ICON_HEADPHONES =
    '<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>';

  function renderMicDeck() {
    if (!els.micDeck) return;
    if (state.micState === 'off') {
      els.micDeck.innerHTML =
        '<button class="hw-pad hw-pad-off" id="micPrimaryAction" type="button">' +
        svgIcon(ICON_MIC) +
        '<span>Start Mic</span>' +
        '</button>';
      $('micPrimaryAction').addEventListener('click', function (e) {
        spawnRipple(e.currentTarget, e.clientX, e.clientY);
        stopAutoTour();
        state.micState = 'live';
        state.sessionSeconds = 0;
        state.lastTimerTick = performance.now();
        syncUI();
      });
    } else if (state.micState === 'live') {
      els.micDeck.innerHTML =
        '<button class="hw-pad hw-pad-live" id="micPrimaryAction" type="button">' +
        svgIcon(ICON_MIC_OFF) +
        '<span>Mute</span>' +
        '</button>' +
        '<button class="hw-pad hw-pad-stop" id="micStopAction" type="button"><span>Stop</span></button>';
      $('micPrimaryAction').addEventListener('click', function (e) {
        spawnRipple(e.currentTarget, e.clientX, e.clientY);
        stopAutoTour();
        state.micState = 'muted';
        scopeHistory.fill(-48);
        waveBuffer.fill(0);
        syncUI();
      });
      $('micStopAction').addEventListener('click', function (e) {
        spawnRipple(e.currentTarget, e.clientX, e.clientY);
        stopAutoTour();
        state.micState = 'off';
        scopeHistory.fill(-48);
        waveBuffer.fill(0);
        syncUI();
      });
    } else {
      els.micDeck.innerHTML =
        '<button class="hw-pad hw-pad-muted" id="micPrimaryAction" type="button">' +
        svgIcon(ICON_MIC) +
        '<span>Unmute</span>' +
        '</button>' +
        '<button class="hw-pad hw-pad-stop" id="micStopAction" type="button"><span>Stop</span></button>';
      $('micPrimaryAction').addEventListener('click', function (e) {
        spawnRipple(e.currentTarget, e.clientX, e.clientY);
        stopAutoTour();
        state.micState = 'live';
        syncUI();
      });
      $('micStopAction').addEventListener('click', function (e) {
        spawnRipple(e.currentTarget, e.clientX, e.clientY);
        stopAutoTour();
        state.micState = 'off';
        scopeHistory.fill(-48);
        waveBuffer.fill(0);
        syncUI();
      });
    }
  }

  function updateEqCurveSvg() {
    if (!els.eqCurvePath || !els.eqCurveArea) return;
    var lowY = 28 - state.currentEq.low * 4.5;
    var midY = 28 - state.currentEq.mid * 4.5;
    var highY = 28 - state.currentEq.high * 4.5;
    var d =
      'M 0 ' + lowY.toFixed(2) +
      ' C 45 ' + lowY.toFixed(2) + ', 65 ' + lowY.toFixed(2) + ', 105 ' + ((lowY + midY) / 2).toFixed(2) +
      ' C 135 ' + midY.toFixed(2) + ', 160 ' + midY.toFixed(2) + ', 180 ' + midY.toFixed(2) +
      ' C 205 ' + midY.toFixed(2) + ', 230 ' + midY.toFixed(2) + ', 255 ' + ((midY + highY) / 2).toFixed(2) +
      ' C 295 ' + highY.toFixed(2) + ', 320 ' + highY.toFixed(2) + ', 360 ' + highY.toFixed(2);
    els.eqCurvePath.setAttribute('d', d);
    els.eqCurveArea.setAttribute('d', d + ' L 360 56 L 0 56 Z');
  }

  function syncUI() {
    var denoiser = DENOISERS[state.denoiserIdx];
    var eq = EQ_PRESETS[state.eqIdx];
    var modeIdx = Math.max(0, MODES.indexOf(state.mode));

    // Stage status dots
    var dotClass = 'status-dot' + (state.micState === 'live' ? ' live' : state.micState === 'muted' ? ' muted' : '');
    if (els.stageLinkDot) els.stageLinkDot.className = dotClass;
    if (els.phoneHostDot) els.phoneHostDot.className = dotClass;

    // 1. Microphone surface
    if (els.micStatusPill) {
      els.micStatusPill.className =
        'ch-state mono ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
    }
    if (els.micStatusText) {
      els.micStatusText.textContent =
        state.micState === 'live' ? 'LIVE' : state.micState === 'muted' ? 'MUTED' : 'OFF';
    }
    if (els.micDbfs && state.micState !== 'live') {
      els.micDbfs.textContent = '--.-';
    }
    if (els.micTimer) {
      els.micTimer.textContent = state.micState === 'off' ? '00:00:00' : formatTimer(state.sessionSeconds);
    }
    if (els.denoiserBtnLabel) els.denoiserBtnLabel.textContent = denoiser;
    if (els.eqBtnLabel) els.eqBtnLabel.textContent = eq.short;
    renderMicDeck();

    // 2. PC Audio surface
    if (els.pcStatusPill) {
      els.pcStatusPill.className = 'ch-state mono ' + (state.pcListening ? 'listening' : '');
    }
    if (els.pcStatusText) {
      els.pcStatusText.textContent = state.pcListening ? 'LISTENING' : 'OFF';
    }
    if (els.pcVolText) els.pcVolText.textContent = state.pcVolume + '%';
    var pct = (state.pcVolume / 200) * 100;
    if (els.pcFaderFill) {
      els.pcFaderFill.style.width = pct + '%';
      els.pcFaderFill.classList.toggle('active', state.pcListening);
    }
    if (els.pcFaderThumb) els.pcFaderThumb.style.left = pct + '%';
    if (els.pcFader) {
      els.pcFader.setAttribute('aria-valuenow', String(state.pcVolume));
      els.pcFader.setAttribute('aria-valuetext', state.pcVolume + ' percent');
    }

    if (els.pcPadBtn) {
      if (state.pcListening) {
        els.pcPadBtn.className = 'hw-pad hw-pad-listening';
        els.pcPadBtn.innerHTML = svgIcon(ICON_SPEAKER) + '<span>Stop PC Audio</span>';
      } else {
        els.pcPadBtn.className = 'hw-pad hw-pad-off';
        els.pcPadBtn.innerHTML = svgIcon(ICON_HEADPHONES) + '<span>Start PC Audio</span>';
      }
    }

    // 3. Whisper-quiet QUIC signal lines
    if (els.txTrack) {
      els.txTrack.className =
        'signal-lane tx ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
    }
    if (els.rxTrack) {
      els.rxTrack.className = 'signal-lane rx ' + (state.pcListening ? 'live' : '');
      var speedSec = Math.max(0.6, 1.7 - (state.pcVolume / 200) * 1.05).toFixed(2);
      els.rxTrack.style.setProperty('--rx-speed', speedSec + 's');
    }

    // 4. Sliding mode pill & panels
    if (els.modeSegmented) {
      els.modeSegmented.style.setProperty('--mode-idx', String(modeIdx));
    }
    for (var i = 0; i < modeButtons.length; i++) {
      var btn = modeButtons[i];
      var active = btn.getAttribute('data-mode') === state.mode;
      btn.classList.toggle('active', active);
      btn.setAttribute('aria-selected', active ? 'true' : 'false');
    }
    for (var j = 0; j < modePanels.length; j++) {
      var panel = modePanels[j];
      panel.classList.toggle('active', panel.id === 'panel-' + state.mode);
    }

    // Monitor topbar dynamic state
    if (els.monitorInputStatus) {
      els.monitorInputStatus.className =
        'monitor-state mono ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
      els.monitorInputStatus.textContent =
        state.micState === 'live'
          ? 'omamic Mic · ' + denoiser
          : state.micState === 'muted'
            ? 'MUTED'
            : 'Standby';
    }

    // Mode 1: AI Dictation
    if (els.aiCaret && els.aiStateNote && els.aiDspNote) {
      if (state.micState === 'live') {
        els.aiCaret.style.display = 'inline-block';
        els.aiStateNote.textContent = 'Local Whisper · 0 cloud hops';
        els.aiDspNote.textContent = denoiser + ' · ' + eq.short;
      } else if (state.micState === 'muted') {
        els.aiCaret.style.display = 'none';
        els.aiStateNote.textContent = 'Paused — tap Unmute on phone';
        els.aiDspNote.textContent = 'Muted';
      } else {
        els.aiCaret.style.display = 'none';
        els.aiStateNote.textContent = 'Waiting for omamic microphone';
        els.aiDspNote.textContent = 'Standby';
      }
    }

    // Mode 2: Gaming
    if (els.gameMicHud && els.gameMicHudText && els.squadMarv && els.squadMarvBadge) {
      if (state.micState === 'muted') {
        els.gameMicHud.className = 'game-pill game-comms muted';
        els.gameMicHudText.textContent = 'COMMS MUTED';
        els.squadMarv.className = 'squad-row muted-user';
        els.squadMarvBadge.textContent = 'MUTED';
        if (els.squadMarvMeter) els.squadMarvMeter.style.transform = 'scaleX(0)';
      } else if (state.micState === 'off') {
        els.gameMicHud.className = 'game-pill game-comms';
        els.gameMicHudText.textContent = 'COMMS OFF';
        els.squadMarv.className = 'squad-row';
        els.squadMarvBadge.textContent = 'OFF';
        if (els.squadMarvMeter) els.squadMarvMeter.style.transform = 'scaleX(0)';
      } else {
        els.gameMicHud.className = 'game-pill game-comms live';
        els.gameMicHudText.textContent = 'COMMS LIVE';
        els.squadMarv.className = 'squad-row';
        els.squadMarvBadge.textContent = 'LIVE';
        if (els.squadMarvMeter) els.squadMarvMeter.style.transform = 'scaleX(0.100)';
      }
    }

    // Mode 3: Streaming
    for (var d = 0; d < streamDnButtons.length; d++) {
      var dnBtn = streamDnButtons[d];
      dnBtn.classList.toggle('active', Number(dnBtn.getAttribute('data-dn-idx')) === state.denoiserIdx);
    }
    if (els.streamEqLabel) els.streamEqLabel.textContent = eq.label;
    if (els.streamSpecFooter) {
      var floorLabel = denoiser === 'Off' ? '-34 dB' : denoiser === 'RNNoise' ? '-52 dB' : '-68 dB';
      var clarityLabel = denoiser === 'Off' ? 'Raw room' : denoiser === 'RNNoise' ? 'Clean voice' : 'Broadcast clarity';
      els.streamSpecFooter.textContent = 'Noise Floor ' + floorLabel + ' · ' + clarityLabel;
    }
    if (els.streamPillText) {
      els.streamPillText.textContent =
        state.micState === 'live'
          ? denoiser + ' Active'
          : state.micState === 'muted'
            ? 'Mic Muted'
            : 'Standby';
    }

    // Monitor bottom audio-out footer strip
    if (els.monitorRxStrip) {
      els.monitorRxStrip.classList.toggle('active', state.pcListening);
    }
    var contextLabel =
      state.mode === 'ai'
        ? 'System & Voice Audio'
        : state.mode === 'gaming'
          ? 'VALORANT · Game Audio'
          : 'OBS Monitor & Alerts';
    if (els.monitorRxContext) els.monitorRxContext.textContent = contextLabel;
    if (els.rxGameThumb) els.rxGameThumb.hidden = state.mode !== 'gaming';
    if (els.monitorRxText) {
      els.monitorRxText.textContent = state.pcListening
        ? 'Phone \u2190 ' + state.pcVolume + '%'
        : 'Local speakers';
    }

    syncTourUi();
    if (reducedMotion) {
      var targetEqNow = EQ_PRESETS[state.eqIdx];
      state.currentEq.low = targetEqNow.low;
      state.currentEq.mid = targetEqNow.mid;
      state.currentEq.high = targetEqNow.high;
      updateEqCurveSvg();
      updateRxBars(performance.now() / 1000);
      drawPhoneScope();
      drawStreamWave();
    }
  }

  function updateRxBars(t) {
    var volScale = state.pcListening ? Math.max(0.2, state.pcVolume / 150) : 0;
    for (var b = 0; b < els.rxBars.length; b++) {
      if (!state.pcListening) {
        els.rxBars[b].style.transform = 'scaleY(0.18)';
      } else if (reducedMotion) {
        var staticScale = 0.35 + ((b % 3) * 0.22);
        els.rxBars[b].style.transform = 'scaleY(' + Math.min(1, staticScale * volScale).toFixed(3) + ')';
      } else {
        var scale = 0.2 + Math.abs(Math.sin(t * 7.2 + b * 1.35)) * 0.8 * volScale;
        els.rxBars[b].style.transform = 'scaleY(' + Math.min(1, scale).toFixed(3) + ')';
      }
    }
  }

  function stepMode(delta, fromUser) {
    if (fromUser) stopAutoTour();
    var idx = MODES.indexOf(state.mode);
    state.mode = MODES[(idx + delta + MODES.length) % MODES.length];
    state.tourElapsedMs = 0;
    setTourProgress(0);
    syncUI();
  }

  /* ==========================================================================
     HiDPI Canvases (Immediate redraw on theme switch & resize)
     ========================================================================== */

  function resizeCanvas(canvas) {
    if (!canvas) return;
    var rect = canvas.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return;
    var dpr = window.devicePixelRatio || 1;
    var w = Math.max(1, Math.round(rect.width * dpr));
    var h = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
  }

  function drawPhoneScope() {
    if (!phoneCtx || !els.phoneCanvas) return;
    resizeCanvas(els.phoneCanvas);
    var w = els.phoneCanvas.width;
    var h = els.phoneCanvas.height;
    if (w < 2 || h < 2) return;
    var dpr = window.devicePixelRatio || 1;

    phoneCtx.clearRect(0, 0, w, h);

    var fg = getCssVar('--fg-primary', '#c1c497');
    var hairline = hexToRgba(fg, 0.09);
    var mutedBar = hexToRgba(fg, 0.12);
    var accent = getCssVar('--accent-primary', '#509475');
    var warning = getCssVar('--status-warning', '#e5c736');
    var danger = getCssVar('--status-danger', '#dca19e');

    phoneCtx.strokeStyle = hairline;
    phoneCtx.lineWidth = Math.max(1, Math.round(dpr));
    [-24, -12, -6].forEach(function (db) {
      var norm = (db + 48) / 48;
      var y = Math.round(h - norm * (h - 6 * dpr) - 3 * dpr) + 0.5;
      phoneCtx.beginPath();
      phoneCtx.moveTo(0, y);
      phoneCtx.lineTo(w, y);
      phoneCtx.stroke();
    });

    var step = w / HISTORY_LEN;
    var barW = Math.max(1.25 * dpr, step * 0.56);

    for (var i = 0; i < HISTORY_LEN; i++) {
      var db = scopeHistory[i];
      var norm = Math.max(0, Math.min(1, (db + 48) / 48));
      var barH = Math.max(2 * dpr, norm * (h - 6 * dpr));
      var x = i * step;
      var y = h - 3 * dpr - barH;

      if (state.micState !== 'live') {
        phoneCtx.fillStyle = mutedBar;
      } else if (db >= -2) {
        phoneCtx.fillStyle = danger;
      } else if (db >= -6) {
        phoneCtx.fillStyle = warning;
      } else {
        phoneCtx.fillStyle = accent;
      }
      phoneCtx.fillRect(x, y, barW, barH);
    }
  }

  function drawStreamWave() {
    if (!streamCtx || !els.streamCanvas || state.mode !== 'streaming') return;
    resizeCanvas(els.streamCanvas);
    var w = els.streamCanvas.width;
    var h = els.streamCanvas.height;
    if (w < 2 || h < 2) return;
    var dpr = window.devicePixelRatio || 1;

    streamCtx.clearRect(0, 0, w, h);

    var fg = getCssVar('--fg-primary', '#c1c497');
    var hairline = hexToRgba(fg, 0.11);
    var accent = getCssVar('--accent-primary', '#509475');
    var muted = getCssVar('--fg-muted', '#6d7f74');

    // Center axis hairline
    streamCtx.strokeStyle = hairline;
    streamCtx.lineWidth = Math.max(1, Math.round(dpr));
    var midY = Math.round(h / 2) + 0.5;
    streamCtx.beginPath();
    streamCtx.moveTo(0, midY);
    streamCtx.lineTo(w, midY);
    streamCtx.stroke();

    // Waveform
    streamCtx.strokeStyle = state.micState === 'live' ? accent : muted;
    streamCtx.lineWidth = 1.65 * dpr;
    streamCtx.lineJoin = 'round';
    streamCtx.beginPath();
    for (var i = 0; i < WAVE_LEN; i++) {
      var x = (i / (WAVE_LEN - 1)) * w;
      var amp = waveBuffer[i] * (h * 0.42);
      var y = h / 2 - amp;
      if (i === 0) streamCtx.moveTo(x, y);
      else streamCtx.lineTo(x, y);
    }
    streamCtx.stroke();
  }

  /* ==========================================================================
     Event Wiring
     ========================================================================== */

  function openPicker() {
    var api = themeApi();
    if (api) api.openPicker();
  }

  if (els.openThemePickerBtn) els.openThemePickerBtn.addEventListener('click', openPicker);
  if (els.heroThemeCueBtn) els.heroThemeCueBtn.addEventListener('click', openPicker);
  if (els.sectionOpenPickerBtn) els.sectionOpenPickerBtn.addEventListener('click', openPicker);
  if (els.footerThemeBtn) els.footerThemeBtn.addEventListener('click', openPicker);

  if (els.phoneThemePick) {
    els.phoneThemePick.addEventListener('click', function () {
      stopAutoTour();
      openPicker();
    });
  }
  if (els.phoneThemePrev) {
    els.phoneThemePrev.addEventListener('click', function () {
      stopAutoTour();
      var api = themeApi();
      if (api) api.stepTheme(-1);
    });
  }
  if (els.phoneThemeNext) {
    els.phoneThemeNext.addEventListener('click', function () {
      stopAutoTour();
      var api = themeApi();
      if (api) api.stepTheme(1);
    });
  }

  if (els.denoiserBtn) {
    els.denoiserBtn.addEventListener('click', function () {
      stopAutoTour();
      state.denoiserIdx = (state.denoiserIdx + 1) % DENOISERS.length;
      syncUI();
    });
  }
  if (els.eqBtn) {
    els.eqBtn.addEventListener('click', function () {
      stopAutoTour();
      state.eqIdx = (state.eqIdx + 1) % EQ_PRESETS.length;
      syncUI();
    });
  }
  if (els.pcPadBtn) {
    els.pcPadBtn.addEventListener('click', function (e) {
      spawnRipple(e.currentTarget, e.clientX, e.clientY);
      stopAutoTour();
      state.pcListening = !state.pcListening;
      syncUI();
    });
  }

  for (var m = 0; m < modeButtons.length; m++) {
    modeButtons[m].addEventListener('click', function () {
      stopAutoTour();
      state.mode = this.getAttribute('data-mode');
      syncUI();
      drawStreamWave();
    });
  }
  if (els.prevModeBtn) {
    els.prevModeBtn.addEventListener('click', function () {
      stepMode(-1, true);
      drawStreamWave();
    });
  }
  if (els.nextModeBtn) {
    els.nextModeBtn.addEventListener('click', function () {
      stepMode(1, true);
      drawStreamWave();
    });
  }

  for (var n = 0; n < streamDnButtons.length; n++) {
    streamDnButtons[n].addEventListener('click', function () {
      stopAutoTour();
      state.denoiserIdx = Number(this.getAttribute('data-dn-idx'));
      syncUI();
    });
  }

  if (els.tourToggle) {
    els.tourToggle.addEventListener('click', function () {
      state.autoTour = !state.autoTour;
      state.tourElapsedMs = 0;
      setTourProgress(0);
      syncTourUi();
    });
  }

  /* PrecisionFader: Pointer drag + 100% magnetic detent + double-click reset + keyboard */
  var draggingFader = false;
  function updateFaderFromClientX(clientX) {
    if (!els.pcFader) return;
    var rect = els.pcFader.getBoundingClientRect();
    if (rect.width <= 0) return;
    var ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    var val = Math.round(ratio * 200);
    if (Math.abs(val - 100) <= 6) val = 100;
    state.pcVolume = val;
    syncUI();
  }

  if (els.pcFader) {
    els.pcFader.addEventListener('pointerdown', function (e) {
      stopAutoTour();
      draggingFader = true;
      if (typeof els.pcFader.setPointerCapture === 'function') {
        try {
          els.pcFader.setPointerCapture(e.pointerId);
        } catch (err) {
          /* ignore */
        }
      }
      updateFaderFromClientX(e.clientX);
    });

    els.pcFader.addEventListener('pointermove', function (e) {
      if (!draggingFader) return;
      updateFaderFromClientX(e.clientX);
    });

    els.pcFader.addEventListener('pointerup', function () {
      draggingFader = false;
    });

    els.pcFader.addEventListener('pointercancel', function () {
      draggingFader = false;
    });

    els.pcFader.addEventListener('dblclick', function () {
      stopAutoTour();
      state.pcVolume = 100;
      syncUI();
    });

    els.pcFader.addEventListener('keydown', function (e) {
      var step = e.shiftKey ? 10 : 5;
      var handled = true;
      if (e.key === 'ArrowRight' || e.key === 'ArrowUp') {
        state.pcVolume = Math.min(200, state.pcVolume + step);
      } else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') {
        state.pcVolume = Math.max(0, state.pcVolume - step);
      } else if (e.key === 'Home') {
        state.pcVolume = 0;
      } else if (e.key === 'End') {
        state.pcVolume = 200;
      } else {
        handled = false;
      }
      if (handled) {
        e.preventDefault();
        stopAutoTour();
        syncUI();
      }
    });
  }

  /* Install OS tabs + OS auto-detection + clipboard copy with fallback */
  function selectOs(os) {
    if (os !== 'windows' && !OS_CONFIG[os]) return;
    for (var k = 0; k < osTabs.length; k++) {
      var active = osTabs[k].getAttribute('data-os') === os;
      osTabs[k].classList.toggle('active', active);
      osTabs[k].setAttribute('aria-selected', active ? 'true' : 'false');
    }
    if (os === 'windows') {
      if (els.cliPanelCode) els.cliPanelCode.hidden = true;
      if (els.cliPanelWindows) els.cliPanelWindows.hidden = false;
    } else {
      if (els.cliPanelCode) els.cliPanelCode.hidden = false;
      if (els.cliPanelWindows) els.cliPanelWindows.hidden = true;
      if (els.cliCmd) els.cliCmd.textContent = OS_CONFIG[os].text;
      if (els.cliHint) els.cliHint.textContent = OS_CONFIG[os].hint;
    }
    if (els.copyCliBtn) els.copyCliBtn.textContent = 'Copy';
  }

  function detectOs() {
    var ua = String(navigator.userAgent || '').toLowerCase();
    var platform = String(navigator.platform || '').toLowerCase();
    if (ua.indexOf('android') !== -1) return 'windows';
    if (ua.indexOf('windows') !== -1 || platform.indexOf('win') === 0) return 'windows';
    if (ua.indexOf('linux') !== -1 || platform.indexOf('linux') !== -1) return 'linux';
    return 'windows';
  }

  for (var o = 0; o < osTabs.length; o++) {
    osTabs[o].addEventListener('click', function () {
      selectOs(this.getAttribute('data-os'));
    });
  }
  selectOs(detectOs());

  function fallbackCopy(text) {
    var ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    var ok = false;
    try {
      ok = document.execCommand('copy');
    } catch (e) {
      ok = false;
    }
    document.body.removeChild(ta);
    return ok;
  }

  function wireCopy(button, source) {
    if (!button || !source) return;
    button.addEventListener('click', function () {
      var text = source.textContent || '';
      var done = function (ok) {
        button.textContent = ok ? 'Copied' : 'Select';
        window.setTimeout(function () {
          button.textContent = 'Copy';
        }, 1600);
      };
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        navigator.clipboard.writeText(text).then(
          function () {
            done(true);
          },
          function () {
            done(fallbackCopy(text));
          }
        );
      } else {
        done(fallbackCopy(text));
      }
    });
  }

  wireCopy(els.copyCliBtn, els.cliCmd);
  wireCopy(els.copyWinBtn, els.winCmd);

  window.addEventListener('omamic-theme', function (event) {
    syncThemeLabels(event && event.detail);
    drawPhoneScope();
    drawStreamWave();
  });

  window.addEventListener('resize', function () {
    drawPhoneScope();
    drawStreamWave();
  });

  /* ==========================================================================
     60 FPS Animation Loop
     ========================================================================== */

  var lastFrame = performance.now();
  function animate(now) {
    var dt = Math.min(0.1, Math.max(0, (now - lastFrame) / 1000));
    lastFrame = now;
    var t = now / 1000;

    // 1. Auto Tour progress & advance (7s per mode, GPU scaleX)
    if (state.autoTour) {
      state.tourElapsedMs += dt * 1000;
      setTourProgress(state.tourElapsedMs / TOUR_DURATION_MS);
      if (state.tourElapsedMs >= TOUR_DURATION_MS) {
        stepMode(1, false);
      }
    }

    // 2. Session timer
    if (state.micState !== 'off' && now - state.lastTimerTick >= 1000) {
      state.sessionSeconds += 1;
      state.lastTimerTick = now;
      if (els.micTimer) els.micTimer.textContent = formatTimer(state.sessionSeconds);
    }

    // 3. Smooth EQ curve morph
    var targetEq = EQ_PRESETS[state.eqIdx];
    var lerp = Math.min(1, dt * 10);
    state.currentEq.low += (targetEq.low - state.currentEq.low) * lerp;
    state.currentEq.mid += (targetEq.mid - state.currentEq.mid) * lerp;
    state.currentEq.high += (targetEq.high - state.currentEq.high) * lerp;
    if (state.mode === 'streaming') updateEqCurveSvg();

    // 4. Synthesize speech cadence + denoiser floor
    var denoiser = DENOISERS[state.denoiserIdx];
    var speechCadence = Math.max(0, Math.sin(t * 2.15) * Math.sin(t * 5.6) + 0.36);
    var noiseFloorDb = denoiser === 'Off' ? -33 : denoiser === 'RNNoise' ? -44 : -47.5;

    var db = -48;
    if (state.micState === 'live') {
      var voiceDb = -43 + speechCadence * 31 + (Math.random() - 0.5) * 3.5;
      db = Math.max(noiseFloorDb + (Math.random() - 0.5) * 2.4, Math.min(-2.1, voiceDb));
    }
    state.currentDb = db;

    scopeSampleAccum += dt;
    if (scopeSampleAccum >= 0.03) {
      scopeSampleAccum = 0;
      scopeHistory.copyWithin(0, 1);
      scopeHistory[HISTORY_LEN - 1] = db;

      if (state.micState === 'live' && els.micDbfs) {
        els.micDbfs.textContent = db.toFixed(1);
      }

      if (state.mode === 'gaming' && state.micState === 'live' && els.squadMarv && els.squadMarvBadge) {
        var talking = db > -31;
        els.squadMarv.classList.toggle('speaking', talking);
        els.squadMarvBadge.textContent = talking ? 'SPEAKING' : 'LIVE';
        if (els.squadMarvMeter) {
          var meterRatio = Math.max(0, Math.min(1, (db + 48) / 46));
          els.squadMarvMeter.style.transform = 'scaleX(' + (talking ? meterRatio.toFixed(3) : '0.100') + ')';
        }
      }
    }

    // 5. Streaming denoiser waveform
    waveBuffer.copyWithin(0, 1);
    if (state.micState === 'live') {
      var noiseAmp = denoiser === 'Off' ? 0.25 : denoiser === 'RNNoise' ? 0.07 : 0.014;
      var voiceAmp = speechCadence * 0.68 * Math.sin(t * 36);
      waveBuffer[WAVE_LEN - 1] = Math.max(-0.95, Math.min(0.95, voiceAmp + (Math.random() - 0.5) * noiseAmp));
    } else {
      waveBuffer[WAVE_LEN - 1] = 0;
    }

    // 6. AI Dictation live typing
    if (els.aiTranscript) {
      if (state.mode === 'ai' && state.micState === 'live' && !reducedMotion) {
        state.aiCharAccum += dt * 24;
        if (state.aiCharAccum >= 1) {
          var chars = Math.floor(state.aiCharAccum);
          state.aiCharAccum -= chars;
          state.aiCharIdx += chars;
          var line = AI_LINES[state.aiLineIdx];
          if (state.aiCharIdx > line.length + 28) {
            state.aiLineIdx = (state.aiLineIdx + 1) % AI_LINES.length;
            state.aiCharIdx = 0;
          }
          els.aiTranscript.textContent = line.slice(0, Math.min(line.length, state.aiCharIdx));
        }
      } else if (els.aiTranscript.textContent === '') {
        els.aiTranscript.textContent = AI_LINES[state.aiLineIdx].slice(0, state.aiCharIdx);
      }
    }

    // 7. PC Audio output level bars (GPU scaleY)
    updateRxBars(t);

    if (!reducedMotion) {
      drawPhoneScope();
      drawStreamWave();
      window.requestAnimationFrame(animate);
    }
  }

  function init() {
    var api = themeApi();
    if (api && els.inlineThemeStrip) {
      api.renderInlineThemeStrip(els.inlineThemeStrip);
    }
    syncThemeLabels();
    syncUI();
    updateEqCurveSvg();
    if (els.aiTranscript) {
      els.aiTranscript.textContent = reducedMotion
        ? AI_LINES[0]
        : AI_LINES[0].slice(0, state.aiCharIdx);
    }
    drawPhoneScope();
    drawStreamWave();
    if (!reducedMotion) {
      window.requestAnimationFrame(animate);
    }
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
