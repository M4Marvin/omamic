(function () {
  'use strict';

  var DENOISERS = ['Off', 'RNNoise', 'DFN3'];
  var EQ_PRESETS = [
    { id: 'warm', label: 'Warm', short: 'EQ Warm', low: 3.5, mid: -1.0, high: 0.6 },
    { id: 'broadcast', label: 'Broadcast', short: 'EQ Broadcast', low: -2.6, mid: 2.6, high: 3.2 },
    { id: 'flat', label: 'Flat', short: 'EQ Flat', low: 0, mid: 0, high: 0 },
  ];
  var SOURCES = ['System default', 'Game Audio', 'Analog Stereo', 'HDMI Audio'];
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

  var state = {
    micState: 'live', // 'off' | 'live' | 'muted'
    pcListening: true,
    pcVolume: 100, // 0..200
    denoiserIdx: 2, // 0=Off, 1=RNNoise, 2=DFN3
    eqIdx: 0, // 0=Warm, 1=Broadcast, 2=Flat
    sourceIdx: 0,
    mode: 'ai',
    autoTour: true,
    tourElapsedMs: 0,
    sessionSeconds: 12,
    lastTimerTick: performance.now(),
    currentEq: { low: 3.5, mid: -1.0, high: 0.6 },
    currentDb: -28.4,
    aiLineIdx: 0,
    aiCharIdx: 32,
    aiCharAccum: 0,
  };

  var HISTORY_LEN = 96;
  var scopeHistory = new Float32Array(HISTORY_LEN);
  scopeHistory.fill(-48);
  var scopeSampleAccum = 0;

  var WAVE_LEN = 120;
  var waveBuffer = new Float32Array(WAVE_LEN);

  function $(id) {
    return document.getElementById(id);
  }

  var els = {
    navThemeName: $('navThemeName'),
    phoneThemeName: $('phoneThemeName'),
    openThemePickerBtn: $('openThemePickerBtn'),
    sectionOpenPickerBtn: $('sectionOpenPickerBtn'),
    footerThemeBtn: $('footerThemeBtn'),
    phoneThemePrev: $('phoneThemePrev'),
    phoneThemeNext: $('phoneThemeNext'),
    phoneThemePick: $('phoneThemePick'),
    inlineThemeStrip: $('inlineThemeStrip'),

    tourToggle: $('tourToggle'),
    tourLabel: $('tourLabel'),
    tourProgressBar: $('tourProgressBar'),
    prevModeBtn: $('prevModeBtn'),
    nextModeBtn: $('nextModeBtn'),
    resetBenchBtn: $('resetBenchBtn'),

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
    sourceRow: $('sourceRow'),
    sourceSummary: $('sourceSummary'),
    pcPadBtn: $('pcPadBtn'),

    txLabel: $('txLabel'),
    txTrack: $('txTrack'),
    rxLabel: $('rxLabel'),
    rxTrack: $('rxTrack'),

    monitorInputStatus: $('monitorInputStatus'),
    aiPill: $('aiPill'),
    aiPillText: $('aiPillText'),
    aiTranscript: $('aiTranscript'),
    aiCaret: $('aiCaret'),
    aiStateNote: $('aiStateNote'),

    gameMicHud: $('gameMicHud'),
    gameMicHudText: $('gameMicHudText'),
    squadMarv: $('squadMarv'),
    squadMarvBadge: $('squadMarvBadge'),
    squadMarvMeter: $('squadMarvMeter'),

    streamPillText: $('streamPillText'),
    streamEqLabel: $('streamEqLabel'),
    streamDenoiserVal: $('streamDenoiserVal'),
    streamFloorVal: $('streamFloorVal'),
    streamClarityVal: $('streamClarityVal'),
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
    if (!button) return;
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
    }, 180);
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
    if (els.tourProgressBar) els.tourProgressBar.style.width = '0%';
  }

  function formatTimer(sec) {
    var h = String(Math.floor(sec / 3600)).padStart(2, '0');
    var m = String(Math.floor((sec % 3600) / 60)).padStart(2, '0');
    var s = String(sec % 60).padStart(2, '0');
    return h + ':' + m + ':' + s;
  }

  function svgIcon(inner) {
    return (
      '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" ' +
      'stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
      inner +
      '</svg>'
    );
  }

  var ICON_MIC = '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0"/><path d="M12 18v3"/>';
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
    var lowY = 27 - state.currentEq.low * 4.5;
    var midY = 27 - state.currentEq.mid * 4.5;
    var highY = 27 - state.currentEq.high * 4.5;
    var d =
      'M 0 ' + lowY.toFixed(2) +
      ' C 45 ' + lowY.toFixed(2) + ', 65 ' + lowY.toFixed(2) + ', 105 ' + ((lowY + midY) / 2).toFixed(2) +
      ' C 135 ' + midY.toFixed(2) + ', 160 ' + midY.toFixed(2) + ', 180 ' + midY.toFixed(2) +
      ' C 205 ' + midY.toFixed(2) + ', 230 ' + midY.toFixed(2) + ', 255 ' + ((midY + highY) / 2).toFixed(2) +
      ' C 295 ' + highY.toFixed(2) + ', 320 ' + highY.toFixed(2) + ', 360 ' + highY.toFixed(2);
    els.eqCurvePath.setAttribute('d', d);
    els.eqCurveArea.setAttribute('d', d + ' L 360 54 L 0 54 Z');
  }

  function syncUI() {
    var denoiser = DENOISERS[state.denoiserIdx];
    var eq = EQ_PRESETS[state.eqIdx];
    var source = SOURCES[state.sourceIdx];

    // 1. Microphone card
    if (els.micStatusPill) {
      els.micStatusPill.className =
        'status-pill ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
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

    // 2. PC Audio card
    if (els.pcStatusPill) {
      els.pcStatusPill.className = 'status-pill ' + (state.pcListening ? 'listening' : '');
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
    if (els.sourceSummary) els.sourceSummary.textContent = 'Source · ' + source;

    if (els.pcPadBtn) {
      if (state.pcListening) {
        els.pcPadBtn.className = 'hw-pad hw-pad-listening';
        els.pcPadBtn.innerHTML = svgIcon(ICON_SPEAKER) + '<span>Stop PC Audio</span>';
      } else {
        els.pcPadBtn.className = 'hw-pad hw-pad-off';
        els.pcPadBtn.innerHTML = svgIcon(ICON_HEADPHONES) + '<span>Start PC Audio</span>';
      }
    }

    // 3. QUIC Bridge
    if (els.txTrack) {
      els.txTrack.className =
        'bridge-track tx ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
    }
    if (els.txLabel) {
      els.txLabel.className =
        'bridge-lane-label mono ' + (state.micState === 'live' ? 'live' : state.micState === 'muted' ? 'muted' : '');
    }
    if (els.rxTrack) {
      els.rxTrack.className = 'bridge-track rx ' + (state.pcListening ? 'live' : '');
      var speedSec = Math.max(0.55, 1.5 - (state.pcVolume / 200) * 0.9).toFixed(2);
      els.rxTrack.style.setProperty('--rx-speed', speedSec + 's');
    }
    if (els.rxLabel) {
      els.rxLabel.className = 'bridge-lane-label mono ' + (state.pcListening ? 'live' : '');
    }

    // 4. Mode tabs & panels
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

    if (els.monitorInputStatus) {
      els.monitorInputStatus.textContent =
        state.micState === 'live'
          ? 'PipeWire: omamic Mic (48 kHz · ' + denoiser + ')'
          : state.micState === 'muted'
            ? 'PipeWire: omamic Mic (MUTED)'
            : 'PipeWire: Standby';
    }

    // AI Dictation
    if (els.aiPill && els.aiPillText && els.aiCaret && els.aiStateNote) {
      if (state.micState === 'live') {
        els.aiPill.className = 'status-pill live';
        els.aiPillText.textContent = 'omamic Mic · ' + denoiser;
        els.aiCaret.style.display = 'inline-block';
        els.aiStateNote.textContent = 'Input: omamic Microphone · ' + denoiser + ' active · ' + eq.short;
      } else if (state.micState === 'muted') {
        els.aiPill.className = 'status-pill muted';
        els.aiPillText.textContent = 'Mic muted';
        els.aiCaret.style.display = 'none';
        els.aiStateNote.textContent = 'Transcription paused — tap Unmute on phone';
      } else {
        els.aiPill.className = 'status-pill';
        els.aiPillText.textContent = 'Standby';
        els.aiCaret.style.display = 'none';
        els.aiStateNote.textContent = 'Waiting for omamic microphone...';
      }
    }

    // Gaming
    if (els.gameMicHud && els.gameMicHudText && els.squadMarv && els.squadMarvBadge) {
      if (state.micState === 'muted') {
        els.gameMicHud.className = 'hud-tag hud-comms muted';
        els.gameMicHudText.textContent = 'COMMS MUTED';
        els.squadMarv.className = 'squad-member muted-user';
        els.squadMarvBadge.textContent = 'MUTED';
        if (els.squadMarvMeter) els.squadMarvMeter.style.width = '0%';
      } else if (state.micState === 'off') {
        els.gameMicHud.className = 'hud-tag hud-comms';
        els.gameMicHudText.textContent = 'COMMS OFF';
        els.squadMarv.className = 'squad-member';
        els.squadMarvBadge.textContent = 'OFF';
        if (els.squadMarvMeter) els.squadMarvMeter.style.width = '0%';
      } else {
        els.gameMicHud.className = 'hud-tag hud-comms live';
        els.gameMicHudText.textContent = 'COMMS LIVE';
      }
    }

    // Streaming
    for (var d = 0; d < streamDnButtons.length; d++) {
      var dnBtn = streamDnButtons[d];
      dnBtn.classList.toggle('active', Number(dnBtn.getAttribute('data-dn-idx')) === state.denoiserIdx);
    }
    if (els.streamDenoiserVal) els.streamDenoiserVal.textContent = denoiser;
    if (els.streamEqLabel) els.streamEqLabel.textContent = eq.label;
    if (els.streamFloorVal && els.streamClarityVal) {
      if (denoiser === 'Off') {
        els.streamFloorVal.textContent = '-34 dB';
        els.streamClarityVal.textContent = 'Raw Room';
      } else if (denoiser === 'RNNoise') {
        els.streamFloorVal.textContent = '-52 dB';
        els.streamClarityVal.textContent = 'Clean';
      } else {
        els.streamFloorVal.textContent = '-68 dB';
        els.streamClarityVal.textContent = 'Broadcast';
      }
    }
    if (els.streamPillText) {
      els.streamPillText.textContent =
        state.micState === 'live'
          ? denoiser + ' Active'
          : state.micState === 'muted'
            ? 'Mic Muted'
            : 'Standby';
    }

    // Monitor audio-out strip
    if (els.monitorRxStrip) {
      els.monitorRxStrip.classList.toggle('active', state.pcListening);
    }
    var contextLabel =
      state.mode === 'ai'
        ? 'AI Voice & System Audio'
        : state.mode === 'gaming'
          ? 'Cyberpunk 2077 · Game Audio'
          : 'OBS Monitor & Alerts';
    if (els.monitorRxContext) els.monitorRxContext.textContent = contextLabel;
    if (els.rxGameThumb) els.rxGameThumb.hidden = state.mode !== 'gaming';
    if (els.monitorRxText) {
      els.monitorRxText.textContent = state.pcListening
        ? 'Streaming to phone (' + state.pcVolume + '%)'
        : 'Local speakers';
    }
  }

  function stepMode(delta, fromUser) {
    if (fromUser) stopAutoTour();
    var idx = MODES.indexOf(state.mode);
    state.mode = MODES[(idx + delta + MODES.length) % MODES.length];
    state.tourElapsedMs = 0;
    if (els.tourProgressBar) els.tourProgressBar.style.width = '0%';
    syncUI();
  }

  /* ==========================================================================
     Canvases (HiDPI 60 fps + immediate theme redraw)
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

    var borderSubtle = getCssVar('--border-subtle', '#263027');
    var accent = getCssVar('--accent-primary', '#509475');
    var warning = getCssVar('--status-warning', '#e5c736');
    var danger = getCssVar('--status-danger', '#dca19e');

    phoneCtx.strokeStyle = borderSubtle;
    phoneCtx.lineWidth = Math.max(1, dpr);
    [-24, -12, -6].forEach(function (db) {
      var norm = (db + 48) / 48;
      var y = Math.round(h - norm * (h - 8 * dpr) - 4 * dpr) + 0.5;
      phoneCtx.beginPath();
      phoneCtx.moveTo(0, y);
      phoneCtx.lineTo(w, y);
      phoneCtx.stroke();
    });

    var padX = 4 * dpr;
    var usableW = w - padX * 2;
    var step = usableW / HISTORY_LEN;
    var barW = Math.max(1.5 * dpr, step * 0.58);

    for (var i = 0; i < HISTORY_LEN; i++) {
      var db = scopeHistory[i];
      var norm = Math.max(0, Math.min(1, (db + 48) / 48));
      var barH = Math.max(2 * dpr, norm * (h - 8 * dpr));
      var x = padX + i * step;
      var y = h - 4 * dpr - barH;

      if (state.micState !== 'live') {
        phoneCtx.fillStyle = borderSubtle;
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

    var borderSubtle = getCssVar('--border-subtle', '#263027');
    var accent = getCssVar('--accent-primary', '#509475');
    var muted = getCssVar('--fg-muted', '#6d7f74');

    // Axis line
    streamCtx.strokeStyle = borderSubtle;
    streamCtx.lineWidth = Math.max(1, dpr);
    streamCtx.beginPath();
    streamCtx.moveTo(0, h / 2);
    streamCtx.lineTo(w, h / 2);
    streamCtx.stroke();

    // Waveform
    streamCtx.strokeStyle = state.micState === 'live' ? accent : muted;
    streamCtx.lineWidth = 1.75 * dpr;
    streamCtx.beginPath();
    for (var i = 0; i < WAVE_LEN; i++) {
      var x = (i / (WAVE_LEN - 1)) * w;
      var amp = waveBuffer[i] * (h * 0.41);
      var y = h / 2 - amp;
      if (i === 0) streamCtx.moveTo(x, y);
      else streamCtx.lineTo(x, y);
    }
    streamCtx.stroke();
  }

  /* ==========================================================================
     Event wiring
     ========================================================================== */

  if (els.openThemePickerBtn) {
    els.openThemePickerBtn.addEventListener('click', function () {
      var api = themeApi();
      if (api) api.openPicker();
    });
  }
  if (els.sectionOpenPickerBtn) {
    els.sectionOpenPickerBtn.addEventListener('click', function () {
      var api = themeApi();
      if (api) api.openPicker();
    });
  }
  if (els.footerThemeBtn) {
    els.footerThemeBtn.addEventListener('click', function () {
      var api = themeApi();
      if (api) api.openPicker();
    });
  }
  if (els.phoneThemePick) {
    els.phoneThemePick.addEventListener('click', function () {
      stopAutoTour();
      var api = themeApi();
      if (api) api.openPicker();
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
  if (els.sourceRow) {
    els.sourceRow.addEventListener('click', function () {
      stopAutoTour();
      state.sourceIdx = (state.sourceIdx + 1) % SOURCES.length;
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
    });
  }
  if (els.prevModeBtn) {
    els.prevModeBtn.addEventListener('click', function () {
      stepMode(-1, true);
    });
  }
  if (els.nextModeBtn) {
    els.nextModeBtn.addEventListener('click', function () {
      stepMode(1, true);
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
      els.tourToggle.classList.toggle('auto-on', state.autoTour);
      els.tourToggle.setAttribute('aria-pressed', state.autoTour ? 'true' : 'false');
      if (els.tourLabel) els.tourLabel.textContent = state.autoTour ? 'Auto Tour' : 'Manual';
      if (els.tourProgressBar) els.tourProgressBar.style.width = '0%';
    });
  }

  if (els.resetBenchBtn) {
    els.resetBenchBtn.addEventListener('click', function () {
      stopAutoTour();
      state.micState = 'live';
      state.pcListening = true;
      state.pcVolume = 100;
      state.denoiserIdx = 2;
      state.eqIdx = 0;
      state.sourceIdx = 0;
      state.sessionSeconds = 0;
      state.lastTimerTick = performance.now();
      syncUI();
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

  /* Install OS tabs + clipboard copy with fallback */
  for (var o = 0; o < osTabs.length; o++) {
    osTabs[o].addEventListener('click', function () {
      var os = this.getAttribute('data-os');
      for (var k = 0; k < osTabs.length; k++) {
        var active = osTabs[k] === this;
        osTabs[k].classList.toggle('active', active);
        osTabs[k].setAttribute('aria-selected', active ? 'true' : 'false');
      }
      if (os === 'windows') {
        if (els.cliPanelCode) els.cliPanelCode.hidden = true;
        if (els.cliPanelWindows) els.cliPanelWindows.hidden = false;
      } else if (OS_CONFIG[os]) {
        if (els.cliPanelCode) els.cliPanelCode.hidden = false;
        if (els.cliPanelWindows) els.cliPanelWindows.hidden = true;
        if (els.cliCmd) els.cliCmd.textContent = OS_CONFIG[os].text;
        if (els.cliHint) els.cliHint.textContent = OS_CONFIG[os].hint;
      }
      if (els.copyCliBtn) els.copyCliBtn.textContent = 'Copy';
    });
  }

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

  if (els.copyCliBtn && els.cliCmd) {
    els.copyCliBtn.addEventListener('click', function () {
      var text = els.cliCmd.textContent || '';
      var done = function (ok) {
        els.copyCliBtn.textContent = ok ? 'Copied' : 'Select';
        window.setTimeout(function () {
          if (els.copyCliBtn) els.copyCliBtn.textContent = 'Copy';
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

  /* Redraw live theme-bound canvases and labels on every Omarchy theme change */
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

    // 1. Auto Tour progress & advance (7s per mode)
    if (state.autoTour) {
      state.tourElapsedMs += dt * 1000;
      if (els.tourProgressBar) {
        var progress = Math.min(100, (state.tourElapsedMs / TOUR_DURATION_MS) * 100);
        els.tourProgressBar.style.width = progress.toFixed(2) + '%';
      }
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

    // 4. Synthesize speech cadence + denoiser noise floor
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
          var meterPct = Math.max(0, Math.min(100, ((db + 48) / 46) * 100));
          els.squadMarvMeter.style.width = talking ? meterPct.toFixed(0) + '%' : '10%';
        }
      }
    }

    // 5. Streaming denoiser waveform
    waveBuffer.copyWithin(0, 1);
    if (state.micState === 'live') {
      var noiseAmp = denoiser === 'Off' ? 0.25 : denoiser === 'RNNoise' ? 0.07 : 0.015;
      var voiceAmp = speechCadence * 0.66 * Math.sin(t * 36);
      waveBuffer[WAVE_LEN - 1] = Math.max(-0.95, Math.min(0.95, voiceAmp + (Math.random() - 0.5) * noiseAmp));
    } else {
      waveBuffer[WAVE_LEN - 1] = 0;
    }

    // 6. AI Dictation live typing
    if (els.aiTranscript) {
      if (state.mode === 'ai' && state.micState === 'live') {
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

    // 7. PC Audio output bars on monitor
    var volScale = state.pcListening ? Math.max(0.18, state.pcVolume / 150) : 0;
    for (var b = 0; b < els.rxBars.length; b++) {
      if (!state.pcListening) {
        els.rxBars[b].style.height = '3px';
      } else {
        var barH = 3 + Math.abs(Math.sin(t * 7.2 + b * 1.35)) * 12 * volScale;
        els.rxBars[b].style.height = Math.min(16, Math.round(barH)) + 'px';
      }
    }

    drawPhoneScope();
    drawStreamWave();
    window.requestAnimationFrame(animate);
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
      els.aiTranscript.textContent = AI_LINES[0].slice(0, state.aiCharIdx);
    }
    drawPhoneScope();
    drawStreamWave();
    window.requestAnimationFrame(animate);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
