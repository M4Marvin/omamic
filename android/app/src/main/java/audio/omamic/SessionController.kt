package audio.omamic

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import audio.omamic.native.Computer
import audio.omamic.native.Engine
import audio.omamic.native.Failure
import audio.omamic.native.Identity
import audio.omamic.native.Link
import audio.omamic.native.Pairing
import audio.omamic.native.PairingState
import audio.omamic.native.Route
import audio.omamic.native.SavedComputer
import audio.omamic.native.Settings
import audio.omamic.native.SessionState
import audio.omamic.native.Status
import audio.omamic.native.StatusUpdate
import audio.omamic.native.Subnet
import audio.omamic.native.VoiceEdit
import audio.omamic.native.VoiceSettings
import audio.omamic.native.VoiceField
import audio.omamic.native.defaultPort
import audio.omamic.native.preferEndpoints
import audio.omamic.native.VoiceDraft
import audio.omamic.native.registryCreate
import audio.omamic.native.registryForget
import audio.omamic.native.registryPhone
import audio.omamic.native.registryRemember
import audio.omamic.native.registrySaved
import audio.omamic.native.registrySelect
import audio.omamic.native.registrySelected
import audio.omamic.native.registryUpdateAddress
import audio.omamic.native.voiceFromSettings
import audio.omamic.native.voiceRebase
import audio.omamic.native.voiceToSettings
import audio.omamic.native.voiceApplyEdit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.net.InetSocketAddress
import java.net.SocketAddress

/**
 * Only an in-app camera scan carries an out-of-band fingerprint and token, so
 * only it may skip the SAS comparison. Deep links never do.
 */
internal fun trustedFromCameraQr(fromCamera: Boolean, token: String?, fingerprint: String): Boolean =
    fromCamera && token != null && fingerprint.length == 64

/**
 * The capture source to run. Auto (0) during speaker duplex becomes
 * VOICE_RECOGNITION (6), which engages the platform echo canceller while
 * playback keeps media routing — VoiceCommunication (7) would force call
 * audio. Mic-only or headphones keep Auto so the engine can pick
 * UNPROCESSED when the HAL offers it. An explicit choice always wins.
 */
internal fun effectiveSource(
    requested: Int,
    mic: Boolean,
    playback: Boolean,
    headphones: Boolean,
): Int =
    if (requested == 0 && mic && playback && !headphones) VOICE_RECOGNITION_SOURCE else requested

/**
 * Reconnect discovery (holds the `omamic-nsd` multicast lock) runs only for
 * a chosen computer, and only while the UI is visible or the engine is
 * actively reconnecting. Backgrounded in any other state it must stop so
 * Wi-Fi multicast filtering is not held idle forever.
 */
internal fun reconnectDiscoveryWanted(
    visible: Boolean,
    selected: Boolean,
    state: SessionState?,
): Boolean = selected && (visible || state == SessionState.RECONNECTING)

/** The Nearby (screens) list scan: foreground only, before a computer is chosen. */
internal fun screensDiscoveryWanted(visible: Boolean, selected: Boolean): Boolean =
    visible && !selected

/** AudioManager source VOICE_RECOGNITION: AEC without call routing. */
internal const val VOICE_RECOGNITION_SOURCE = 6

class SessionController(private val app: Application) {

    /** The phone names itself: the desktop's name here would be a lie. */
    private fun phoneDisplayName(): String {
        val clean = android.os.Build.MODEL?.trim().orEmpty()
            .filter { !it.isISOControl() }
            .take(64)
        return clean.ifEmpty { "Android phone" }
    }
    /// Devices that expose the UNPROCESSED capture source let the engine
    /// bypass AOSP's processing chain (source 9 instead of 6).
    private val rawCaptureSupported: Boolean =
        app.getSystemService(AudioManager::class.java)
            ?.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED) == "true"
    private val identityStore = IdentityStore(app)
    private val preferences = Preferences(app)
    /** Process-scoped: an Activity swipe-away never cancels it. */
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _view = MutableStateFlow(UiState.empty())
    internal val view: StateFlow<UiState> = _view.asStateFlow()

    // Test-visible seams (same pattern as `view` above).
    internal var engine: Engine? = null
    internal var engineFingerprint: String? = null
    private var statusLoopJob: Job? = null
    // Confined to Dispatchers.Main.immediate (`scope`): every applyStatus
    // caller runs there, so the monotonic guard needs no lock.
    internal var lastAppliedVersion: ULong = 0uL
    private val engineLock = Mutex()
    private val engineDispatcher = Dispatchers.IO
    private val commandMutex = Mutex()
    private var confirmedAudioActive: Boolean = false
    private var pendingGainsJob: Job? = null
    private var pairing: Pairing? = null
    internal var storedIdentity: ByteArray? = null
    private var trustedMode: Boolean = false
    private var service: SessionService? = null
    private var visible = false
    private var headphonesConnected = false

    private val nsdThread = HandlerThread("omamic-nsd").apply { start() }
    private val nsdHandler = Handler(nsdThread.looper)
    private val screensDiscovery =
        NearbyDiscovery(app, nsdHandler, failed = { reason ->
            _view.value = _view.value.copy(message = UiText(R.string.discovery_unavailable, listOf(reason.resolve(app))), messageKind = NoteKind.DISCOVERY_UNAVAILABLE)
        }) { nearby ->
            scope.launch { onDiscoveryResults(nearby) }
        }
    private val reconnectDiscovery =
        NearbyDiscovery(app, nsdHandler) { nearby ->
            val selected = _view.value.selected ?: return@NearbyDiscovery
            nearby.firstOrNull { it.compatible && it.fingerprint == selected }?.let {
                scope.launch { onDiscovered(it.fingerprint, it.endpoint) }
            }
        }

    private val usbScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val usbChecks = Channel<Unit>(Channel.CONFLATED)
    private var watchUsbWhenIdle = false
    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) { checkUsb() }
    }

    init {
        headphonesConnected = headphonesPresent()
        PermissionGate.onPermissionOutcome = { granted, local ->
            scope.launch { onPermissionOutcome(granted, local) }
        }
        PermissionGate.onStartDiscovery = { scope.launch { startDiscoveryNow() } }
        scope.launch { bootstrap() }
        usbScope.launch { usbLoop() }
        val filter = IntentFilter().apply {
            addAction("android.net.conn.TETHER_STATE_CHANGED")
            addAction("android.hardware.usb.action.USB_STATE")
        }
        if (Build.VERSION.SDK_INT >= 33) {
            app.registerReceiver(usbReceiver, filter, Context.RECEIVER_EXPORTED)
        } else {
            app.registerReceiver(usbReceiver, filter)
        }
    }

    fun onServiceStarted(settings: Settings) {
        _view.value = _view.value.copy(settings = settings)
    }

    fun onServiceStartedFailed(settings: Settings) {
        _view.value = _view.value.copy(settings = settings)
    }

    fun onServiceMute() {
        val current = _view.value.settings
        if (current.mic) {
            val muted = !current.muted
            _view.value = _view.value.copy(settings = current.copy(muted = muted))
            val updated = current.copy(muted = muted)
            scope.launch { engineCommand("mute") { it.applySettings(updated) } }
        }
    }

    /** Wired or wireless headphones change which capture source AEC allows. */
    fun onAudioDevicesChanged() {
        val connected = headphonesPresent()
        if (connected == headphonesConnected) return
        headphonesConnected = connected
        val current = _view.value.settings
        if (confirmedAudioActive && current.source == 0) {
            scope.launch {
                engineCommand("audioRouting") { it.applySettings(routed(current)) }
            }
        }
    }

    private fun headphonesPresent(): Boolean {
        val outputs =
            app.getSystemService(AudioManager::class.java)?.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
                ?: return false
        return outputs.any {
            it.type in
                setOf(
                    AudioDeviceInfo.TYPE_WIRED_HEADSET,
                    AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
                    AudioDeviceInfo.TYPE_USB_HEADSET,
                    AudioDeviceInfo.TYPE_USB_DEVICE,
                    AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
                    AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
                    AudioDeviceInfo.TYPE_BLE_HEADSET,
                )
        }
    }

    private fun routed(settings: Settings): Settings =
        settings.copy(
            source =
                effectiveSource(
                    settings.source,
                    settings.mic,
                    settings.playback,
                    headphonesConnected,
                )
        )

    /**
     * The Activity went away. The controller keeps running: an active stream,
     * a pairing in progress and the process-scoped coroutines all survive.
     */
    fun onUiDetached() {
        visible = false
        syncDiscovery()
    }

    fun attachService(s: SessionService) {
        if (service === s) return
        service = s
    }

    fun detachServiceIf(s: SessionService) {
        if (service === s) service = null
    }

    /** Test-visible liveness of the process scope. */
    internal val scopeActive: Boolean
        get() = scope.isActive
    internal val serviceAttached: Boolean
        get() = service != null

    private suspend fun bootstrap() {
        withContext(Dispatchers.IO) {
            val stored =
                runCatching { identityStore.readRaw() }
                    .onFailure { Log.e("OmamicVM", "identity load failed; starting fresh", it) }
                    .getOrNull()
            if (stored == null) {
                val fresh = registryCreate()
                runCatching { identityStore.writeRaw(fresh) }
                    .onFailure { Log.e("OmamicVM", "identity save failed", it) }
                storedIdentity = fresh
            } else {
                storedIdentity = stored
            }
        }
        val id = storedIdentity
        if (id != null) {
            runCatching { registryPhone(id) }.onSuccess { identity ->
                _view.value = _view.value.copy(
                    paired = !identity.desktop.isEmpty(),
                    desktop = identity.endpoint.toString(),
                    ready = true,
                )
                runCatching { registrySaved(id) }.onSuccess { saved -> _view.value = _view.value.copy(saved = saved) }
                runCatching { registrySelected(id) }.onSuccess { sel -> _view.value = _view.value.copy(selected = sel) }
            }.onFailure {
                _view.value = _view.value.copy(ready = true)
            }
        } else {
            _view.value = _view.value.copy(ready = true)
        }
        // read() clamps stored values, so corrupt preferences cannot poison
        // the settings the engine validates.
        val prefs = withContext(Dispatchers.IO) { preferences.read() }
        val trusted = withContext(Dispatchers.IO) { preferences.trustedMode() }
        _view.value = _view.value.copy(
            settings = _view.value.settings.copy(
                source = prefs.source,
                playbackGain = prefs.playbackGain,
                reconnect = prefs.reconnect,
                rawSupported = rawCaptureSupported,
            ),
            trusted = trusted,
        )
        trustedMode = _view.value.trusted
        if (_view.value.paired) startDiscoveryNow()
    }

    private fun startDiscoveryNow() {
        _view.value = _view.value.copy(discovering = true, message = null)
        if (visible) screensDiscovery.start() else syncDiscovery()
    }

    fun visible(value: Boolean) {
        visible = value
        if (value) reconnect_if_idle()
        syncDiscovery()
    }

    fun startDiscovery() {
        _view.value = _view.value.copy(discovering = true, message = null)
        PermissionGate.ask(false, false, true, app)
    }

    fun refreshDiscovery() {
        _view.value = _view.value.copy(discovering = true)
        screensDiscovery.start()
    }

    /**
     * A pairing link: from the in-app camera scanner or from an ACTION_VIEW
     * deep link. Only the scanner can skip SAS; a link from chat or a browser
     * always shows the 6-digit code (and never forwards the token).
     */
    fun handlePairingUri(rawUri: String, fromCamera: Boolean = false) {
        val parsed = PairingUriParser.parse(rawUri) ?: return
        val trusted = trustedFromCameraQr(fromCamera, parsed.token, parsed.fingerprint)
        pair(
            Computer(
                name = parsed.name,
                fingerprint = parsed.fingerprint,
                endpoint = parsed.endpoint,
                endpoints = listOf(parsed.endpoint),
                version = audio.omamic.native.protocolVersion().toString(),
            ),
            trusted = trusted,
            token = if (trusted) parsed.token else null,
        )
    }

    /** mDNS, manual entry and saved cards always confirm the 6-digit code. */
    fun pair(computer: Computer) = pair(computer, trusted = false, token = null)

    internal fun pair(computer: Computer, trusted: Boolean, token: String?) {
        val stored = storedIdentity ?: return
        // Identity lookup, previous-Pairing cancel and Pairing construction
        // (whose drop can join a thread) all run off the Main thread.
        scope.launch(engineDispatcher) {
            val identity =
                try {
                    registryPhone(stored)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w("OmamicVM", "pairing identity failed", e)
                    return@launch
                }
            pairing?.cancel()
            _view.value = _view.value.copy(pairing = PairingView(computer.name, null, false), message = null)
            val session =
                try {
                    Pairing(
                identity,
                computer.endpoint,
                computer.fingerprint,
                phoneDisplayName(),
                trusted,
                token,
            )
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w("OmamicVM", "pairing create failed", e)
                    _view.value = _view.value.copy(pairing = null)
                    return@launch
                }
            pairing = session
            var seen: PairingState = PairingState.Connecting
            while (true) {
                val next = runCatching { session.nextState(seen) }.getOrElse { break }
                seen = next
                when (next) {
                    is PairingState.Connecting -> {}
                    is PairingState.Reviewing -> {
                        _view.value = _view.value.copy(
                            pairing = PairingView(computer.name, next.code, false)
                        )
                    }
                    is PairingState.Confirming -> {
                        if (trusted) {
                            session.confirm()
                        } else {
                            _view.value = _view.value.copy(
                                pairing = PairingView(computer.name, next.code, true)
                            )
                        }
                    }
                    is PairingState.Accepted -> {
                        val currentStored = storedIdentity ?: break
                        runCatching {
                            registryRemember(
                                currentStored,
                                computer.name,
                                next.certificate,
                                next.endpoint,
                            )
                        }.onSuccess { updated ->
                            storedIdentity = updated
                            identityStore.writeRaw(updated)
                            val saved = runCatching { registrySaved(updated) }.getOrDefault(emptyList())
                            _view.value = _view.value.copy(
                                pairing = null,
                                saved = saved,
                                selected = next.fingerprint,
                                paired = true,
                                desktop = next.endpoint,
                            )
                            connect()
                        }
                        break
                    }
                    is PairingState.Cancelled -> {
                        _view.value = _view.value.copy(pairing = null)
                        break
                    }
                    is PairingState.Failed -> {
                        _view.value = _view.value.copy(
                            pairing = null,
                            message = failureText(next.failure, host = computer.name),
                            messageKind = null,
                        )
                        break
                    }
                }
            }
        }
    }

    fun confirmPair() {
        // confirm() is a blocking native call; never run it on Main.
        scope.launch(engineDispatcher) { pairing?.confirm() }
    }
    fun cancelPair() { pairing?.cancel(); _view.value = _view.value.copy(pairing = null) }

    fun select(computer: SavedComputer) {
        val stored = storedIdentity ?: return
        scope.launch {
            val updated =
                try {
                    withContext(engineDispatcher) {
                        val selectedIdentity = registrySelect(stored, computer.fingerprint)
                        runCatching { identityStore.writeRaw(selectedIdentity) }
                            .onFailure { Log.w("OmamicVM", "identity persist failed", it) }
                        selectedIdentity
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w("OmamicVM", "select failed", e)
                    return@launch
                }
            storedIdentity = updated
            _view.value = _view.value.copy(selected = computer.fingerprint, paired = true, desktop = computer.endpoint.toString())
            syncDiscovery()
            connect()
        }
    }

    fun connect() {
        scope.launch { engineCommand("connect") { it.connect() } }
    }

    fun refreshRoutes() {
        scope.launch { engineCommand("refreshRoutes") { it.refreshRoutes() } }
    }

    fun route(revision: ULong, route: Route) {
        scope.launch { engineCommand("route") { it.route(revision, route) } }
    }

    fun setTrusted(value: Boolean) {
        trustedMode = value
        _view.value = _view.value.copy(trusted = value)
        scope.launch { withContext(Dispatchers.IO) { preferences.write(null, null, null, value) } }
    }

    private fun toNativeDraft(draft: audio.omamic.VoiceDraft) =
        VoiceDraft(
            suppression = draft.suppression,
            levelDb = draft.levelDb.toByte(),
            highPass = draft.highPass,
            voiceGate = draft.voiceGate,
            autoLeveling = draft.autoLeveling,
            eq = draft.eq.map { it.toByte() },
        )

    private fun toInternalDraft(draft: VoiceDraft): audio.omamic.VoiceDraft =
        audio.omamic.VoiceDraft(
            suppression = draft.suppression,
            levelDb = draft.levelDb.toInt(),
            highPass = draft.highPass,
            voiceGate = draft.voiceGate,
            autoLeveling = draft.autoLeveling,
            eq = draft.eq.map { it.toInt() },
        )

    private fun nativeVoiceField(field: audio.omamic.VoiceField): audio.omamic.native.VoiceField =
        when (field) {
            audio.omamic.VoiceField.Suppression -> audio.omamic.native.VoiceField.SUPPRESSION
            audio.omamic.VoiceField.Level -> audio.omamic.native.VoiceField.LEVEL
            audio.omamic.VoiceField.HighPass -> audio.omamic.native.VoiceField.HIGH_PASS
            audio.omamic.VoiceField.VoiceGate -> audio.omamic.native.VoiceField.VOICE_GATE
            audio.omamic.VoiceField.AutoLeveling -> audio.omamic.native.VoiceField.AUTO_LEVELING
            audio.omamic.VoiceField.EqLow -> audio.omamic.native.VoiceField.EQ_LOW
            audio.omamic.VoiceField.EqMid -> audio.omamic.native.VoiceField.EQ_MID
            audio.omamic.VoiceField.EqHigh -> audio.omamic.native.VoiceField.EQ_HIGH
        }

    private fun internalVoiceField(field: audio.omamic.native.VoiceField): audio.omamic.VoiceField =
        when (field) {
            audio.omamic.native.VoiceField.SUPPRESSION -> audio.omamic.VoiceField.Suppression
            audio.omamic.native.VoiceField.LEVEL -> audio.omamic.VoiceField.Level
            audio.omamic.native.VoiceField.HIGH_PASS -> audio.omamic.VoiceField.HighPass
            audio.omamic.native.VoiceField.VOICE_GATE -> audio.omamic.VoiceField.VoiceGate
            audio.omamic.native.VoiceField.AUTO_LEVELING -> audio.omamic.VoiceField.AutoLeveling
            audio.omamic.native.VoiceField.EQ_LOW -> audio.omamic.VoiceField.EqLow
            audio.omamic.native.VoiceField.EQ_MID -> audio.omamic.VoiceField.EqMid
            audio.omamic.native.VoiceField.EQ_HIGH -> audio.omamic.VoiceField.EqHigh
        }
    fun voiceEdit(edit: VoiceEdit) {
        val routes = _view.value.status?.desktopRoutes ?: return
        val current =
            _view.value.voiceDraft?.let { toNativeDraft(it) } ?: voiceFromSettings(routes.voice)
        val applied = voiceApplyEdit(current, edit)
        val field =
            when (edit) {
                is VoiceEdit.Suppression -> audio.omamic.native.VoiceField.SUPPRESSION
                is VoiceEdit.Level -> audio.omamic.native.VoiceField.LEVEL
                is VoiceEdit.HighPass -> audio.omamic.native.VoiceField.HIGH_PASS
                is VoiceEdit.VoiceGate -> audio.omamic.native.VoiceField.VOICE_GATE
                is VoiceEdit.AutoLeveling -> audio.omamic.native.VoiceField.AUTO_LEVELING
                is VoiceEdit.Eq ->
                    when (edit.band.toInt() % 3) {
                        0 -> audio.omamic.native.VoiceField.EQ_LOW
                        1 -> audio.omamic.native.VoiceField.EQ_MID
                        else -> audio.omamic.native.VoiceField.EQ_HIGH
                    }
            }
        val pending = (_view.value.voicePending.map { nativeVoiceField(it) } + field).distinct()
        val rebased = voiceRebase(routes.voice, applied, pending)
        _view.value =
            _view.value.copy(
                voiceDraft = toInternalDraft(rebased.draft),
                voicePending = rebased.pending.map { internalVoiceField(it) },
            )
        val revision = routes.revision
        val settings = voiceToSettings(rebased.draft)
        scope.launch { engineCommand("setVoice") { it.setVoice(revision, settings) } }
    }

    fun edit(settings: Settings) {
        _view.value = _view.value.copy(settings = settings)
        scope.launch { withContext(Dispatchers.IO) { preferences.write(settings.source, settings.playbackGain, settings.reconnect, null) } }
    }

    fun applyGains() {
        val settings = _view.value.settings
        // Coalesce slider storms: cancel the queued gains RPC so only the
        // latest settings are sent instead of N serialized applySettings.
        pendingGainsJob?.cancel()
        // Routed exactly like authorize(): a speaker-duplex gain drag must
        // keep VOICE_RECOGNITION (6) instead of reverting to Auto/unprocessed.
        pendingGainsJob = scope.launch { engineCommand("applySettings") { it.applySettings(routed(settings)) } }
    }

    fun stop() {
        val current = _view.value.settings
        val stopped = current.copy(mic = false, playback = false, muted = false)
        _view.value = _view.value.copy(settings = stopped)
        // Runs on the process scope: a notification STOP must work even when
        // the Activity is gone and the ViewModel is already cleared.
        scope.launch {
            // Preempt any in-flight Connect/Set before queueing behind
            // commandMutex; cancel() is a non-blocking atomic + notify.
            engine?.cancel()
            pendingGainsJob?.cancel()
            engineCommand("stop") { it.applySettings(stopped) }
            // applyStatus tears the service down on the confirmed inactive
            // edge; this backstop covers an engine that never answered.
            if (confirmedAudioActive) {
                confirmedAudioActive = false
                service?.releaseLocks()
                service?.stopIfForeground()
            }
            syncDiscovery()
        }
    }

    /**
     * The service's two-second fallback: a hung engine RPC must never leave a
     * ghost microphone after the notification was dismissed.
     */
    fun forceStopEngine() {
        scope.launch { forceStopEngineSuspend() }
    }

    /**
     * Awaitable forced stop for the service fallback: cancel() preempts any
     * in-flight RPC, then the stop RPC runs on IO under a timeout so a hung
     * engine cannot block the caller forever. Returns only after the attempt
     * finishes or times out.
     */
    suspend fun forceStopEngineSuspend() {
        engine?.cancel()
        val stopped = _view.value.settings.copy(mic = false, playback = false, muted = false)
        withTimeoutOrNull(1_500) {
            withContext(Dispatchers.IO) {
                commandMutex.withLock {
                    runCatching { engine?.applySettings(stopped) }
                        .onFailure { Log.w("OmamicVM", "forced stop failed", it) }
                }
            }
        }
        confirmedAudioActive = false
    }

    fun authorize(settings: Settings?) {
        val next = (settings ?: _view.value.settings).copy(rawSupported = rawCaptureSupported)
        // Never start the foreground service with both directions off:
        // startForegroundService would fail promotion and crash on Android 12+.
        if (!next.mic && !next.playback) {
            edit(next)
            applyGains()
            return
        }
        _view.value = _view.value.copy(settings = next)
        val effective = routed(next)
        scope.launch { engineCommand("authorize") { it.applySettings(effective) } }
        // Pre-validate before startForegroundService: never start a service
        // that cannot promote (mic without RECORD_AUDIO would be rejected).
        if (next.mic &&
            app.checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) !=
                android.content.pm.PackageManager.PERMISSION_GRANTED
        ) {
            Log.w("OmamicVM", "authorize blocked: RECORD_AUDIO not granted")
            return
        }
        // start service
        serviceStart(effective)
    }

    fun forget() {
        val selected = _view.value.selected ?: return
        val stored = storedIdentity ?: return
        val wasActive = confirmedAudioActive
        _view.value = _view.value.copy(selected = null, paired = false, desktop = null, settings = _view.value.settings.copy(mic = false, playback = false))
        syncDiscovery()
        scope.launch {
            try {
                withContext(engineDispatcher) {
                    val updated = registryForget(stored, selected)
                    runCatching { identityStore.writeRaw(updated) }
                        .onFailure { Log.w("OmamicVM", "identity persist failed", it) }
                    storedIdentity = updated
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w("OmamicVM", "forget registry failed", e)
            }
            // Forgetting the selected computer destroys its engine: the pin
            // is gone, so the cached engine must never be reused.
            engineLock.withLock { shutdownEngineLocked() }
            confirmedAudioActive = false
            if (wasActive) service?.stopIfForeground()
        }
    }

    fun refreshReadings() {
        scope.launch {
            val e = engine ?: return@launch
            try {
                val update = withContext(engineDispatcher) { e.status() }
                applyStatus(update)
            } catch (ex: CancellationException) {
                throw ex
            } catch (ex: Exception) {
                Log.w("OmamicVM", "refreshReadings failed", ex)
            }
        }
    }

    // Non-blocking atomic read in the core; safe to call on any thread.
    fun microphoneLevel(): Float? = engine?.microphoneLevel()

    // Construction is serialized and runs on IO: concurrent callers (pairing
    // acceptance, UI taps) must not build two Engines and drop-join one on Main.
    // The selected computer's fingerprint is re-read from the registry on
    // every call: switching computers recreates the engine instead of reusing
    // the first pin forever (which failed with IdentityChanged).
    private suspend fun ensureEngine(): Engine? = engineLock.withLock {
        val stored = storedIdentity ?: return@withLock engine
        val fingerprint =
            withContext(engineDispatcher) {
                runCatching { registrySelected(stored) }.getOrNull()
            }
        if (engine != null && fingerprint == engineFingerprint) {
            engine
        } else {
            val identity =
                withContext(engineDispatcher) {
                    runCatching { registryPhone(stored) }.getOrNull()
                } ?: return@withLock engine
            recreateEngineLocked(identity, fingerprint)
        }
    }

    // Caller must hold engineLock. Replaces the cached engine when the
    // selected computer changed, so a switch never reuses the old pin.
    // `fingerprint` is null only before any computer is paired/selected.
    private suspend fun recreateEngineLocked(identity: Identity, fingerprint: String?): Engine? {
        if (engine != null && engineFingerprint != fingerprint) {
            shutdownEngineLocked()
        }
        return engine ?: withContext(engineDispatcher) {
            val created =
                try {
                    Engine(identity)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    Log.w("OmamicVM", "engine create failed", e)
                    return@withContext null
                }
            engine = created
            engineFingerprint = fingerprint
            statusLoopJob = statusLoop(created)
            created
        }
    }

    // Caller must hold engineLock. Cancels the status loop, shuts the old
    // engine down on IO (shutdown joins its worker thread), and resets the
    // monotonic guard for the next engine's fresh version sequence.
    private suspend fun shutdownEngineLocked() {
        statusLoopJob?.cancel()
        statusLoopJob = null
        val old = engine
        engine = null
        engineFingerprint = null
        lastAppliedVersion = 0uL
        if (old != null) {
            withContext(engineDispatcher) {
                runCatching { old.shutdown() }
                    .onFailure { Log.w("OmamicVM", "engine shutdown failed", it) }
                runCatching { old.close() }
            }
        }
    }

    // Every Engine RPC goes through here so it runs on IO and failures are
    // logged and resynced instead of silently diverging optimistic UI state.
    private suspend fun engineCommand(op: String, call: suspend (Engine) -> StatusUpdate) {
        val active = ensureEngine() ?: return
        try {
            // Serialize every blocking RPC: one in flight at a time, and
            // applyStatus inside the lock so updates cannot land out of order.
            commandMutex.withLock {
                val update = withContext(engineDispatcher) { call(active) }
                applyStatus(update)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("OmamicVM", op + " failed", e)
            refreshStatusAfterFailure(active)
        }
    }

    private suspend fun refreshStatusAfterFailure(active: Engine) {
        try {
            val update = withContext(engineDispatcher) { active.status() }
            applyStatus(update)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("OmamicVM", "status refresh failed", e)
        }
    }

    private fun serviceStart(settings: Settings) {
        val intent = Intent(app, SessionService::class.java).setAction(SessionService.START).putExtra("settings", settings.toBundle())
        if (Build.VERSION.SDK_INT >= 26) app.startForegroundService(intent) else app.startService(intent)
    }

    internal fun applyStatus(update: StatusUpdate) {
        // Monotonic guard: a late statusLoop tick must never resurrect state
        // that a newer reply already superseded (e.g. a stopped mic).
        if (update.version <= lastAppliedVersion) return
        lastAppliedVersion = update.version
        val status = update.status
        // The engine reports raw_supported=false; the device knows better.
        // Auto (0) stays Auto in the UI even when the engine resolved it to
        // VOICE_RECOGNITION for speaker duplex.
        val desired =
            status.desired.copy(
                rawSupported = rawCaptureSupported,
                source = if (_view.value.settings.source == 0) 0 else status.desired.source,
            )
        val connected = status.state == SessionState.AUTHENTICATED || status.state == SessionState.STREAMING
        val inUse = connected && status.owner?.trim()?.isNotEmpty() == true && !status.owned
        _view.value = _view.value.copy(
            settings = desired,
            status = status,
            state = status.state,
            connected = connected,
            pending = false,
            audioPending = false,
            error = status.error,
            microphoneError = status.microphone.error,
            listeningError = status.listening.error,
            microphoneRunning = status.microphone.running,
            listeningRunning = status.listening.running,
            revoked = status.revoked,
            reconnectAllowed = status.reconnectAllowed,
            inUse = inUse,
            owner = status.owner,
            generation = status.ownershipGeneration ?: 0uL,
            owned = status.owned,
            endpoint = status.connectedEndpoint?.toString(),
        )
        status.desktopRoutes?.let { routes ->
            val current =
                _view.value.voiceDraft?.let { toNativeDraft(it) } ?: voiceFromSettings(routes.voice)
            val dirty = _view.value.voicePending.map { nativeVoiceField(it) }
            val rebased = voiceRebase(routes.voice, current, dirty)
            _view.value =
                _view.value.copy(
                    voiceDraft = toInternalDraft(rebased.draft),
                    voicePending = rebased.pending.map { internalVoiceField(it) },
                )
        }
        // Confirmed engine state drives locks/service teardown — never the
        // optimistic UI settings, which stop() mutates before the RPC lands.
        val nowActive = desired.mic || desired.playback
        val shouldHoldLocks =
            status.microphone.running || status.listening.running || status.state == SessionState.RECONNECTING
        if (shouldHoldLocks) {
            service?.holdLocks()
        } else {
            service?.releaseLocks()
        }
        if (nowActive) {
            service?.notify(status.state.toServiceState(), status.microphone.running, desired.muted, status.listening.running, _view.value.desktop ?: "")
        } else if (confirmedAudioActive) {
            // Confirmed active -> inactive edge (UI stop or engine stop):
            // tear the foreground service down exactly once here.
            service?.releaseLocks()
            service?.stopIfForeground()
        }
        confirmedAudioActive = nowActive
        syncDiscovery()
    }

    private fun statusLoop(engine: Engine): Job {
        val job = scope.launch {
            var seen = 0uL
            var backoffMs = 250L
            while (isActive) {
                val update =
                    try {
                        withContext(engineDispatcher) { engine.changes(seen) }
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Failure.EngineClosed) {
                        Log.i("OmamicVM", "statusLoop exiting: engine closed")
                        break
                    } catch (e: Exception) {
                        Log.e("OmamicVM", "statusLoop error", e)
                        if (this@SessionController.engine !== engine) break
                        delay(backoffMs)
                        backoffMs = (backoffMs * 2).coerceAtMost(2000L)
                        continue
                    }
                backoffMs = 250L
                seen = update.version
                applyStatus(update)
            }
        }
        return job
    }

    private suspend fun onPermissionOutcome(granted: Boolean, localNetwork: Boolean) {
        // Simplified: permission results are reflected by service/engine calls.
    }

    private fun currentSubnets(): List<Subnet> =
        UsbRoutes.subnets().map { Subnet(it.address.toUInt(), it.prefixLength.toUByte()) }

    /** USB tether addresses win over Wi-Fi, so a cable move costs no reconnect. */
    private fun preferred(endpoints: List<String>, subnets: List<Subnet> = currentSubnets()): List<String> =
        preferEndpoints(endpoints.distinct(), subnets)

    private fun onDiscoveryResults(nearby: List<NearbyComputer>) {
        val subnets = currentSubnets()
        val computers =
            nearby.map {
                val endpoints = preferred(it.endpoints + it.endpoint, subnets)
                Computer(
                    it.name,
                    it.fingerprint,
                    endpoints.firstOrNull() ?: it.endpoint,
                    endpoints,
                    it.version,
                )
            }
        _view.value =
            _view.value.copy(
                nearby = computers,
                incompatible = computers.filter { !it.compatible() },
                discovering = false,
            )
        syncDiscovery()
    }

    /**
     * Single writer for both discoveries (and their multicast locks).
     * Backgrounded and not reconnecting: both stop, releasing
     * `omamic-nsd` immediately. While visible, screens discovery is left
     * alone once a computer is chosen so explicit user scans survive;
     * [syncDiscovery] only starts it before a choice and stops it in
     * the background.
     */
    private fun syncDiscovery() {
        val selected = _view.value.selected != null
        val state = _view.value.status?.state
        if (screensDiscoveryWanted(visible, selected)) {
            screensDiscovery.start()
        } else if (!visible) {
            screensDiscovery.stop()
            if (_view.value.discovering) _view.value = _view.value.copy(discovering = false)
        }
        if (reconnectDiscoveryWanted(visible, selected, state)) {
            reconnectDiscovery.start()
        } else {
            reconnectDiscovery.stop()
        }
    }

    private fun onDiscovered(fingerprint: String, endpoint: String) {
        if (fingerprint != _view.value.selected) return
        val known =
            _view.value.nearby
                .filter { it.fingerprint == fingerprint }
                .flatMap { it.endpoints }
        val best = preferred(known + endpoint).firstOrNull() ?: endpoint
        scope.launch {
            rememberEndpoint(fingerprint, best)
            if (_view.value.selected != fingerprint) return@launch
            if (_view.value.endpoint == best && _view.value.state != SessionState.RECONNECTING) {
                return@launch
            }
            // No engine means no session to hand over; the saved address is enough.
            if (engine == null) return@launch
            engineCommand("address") { it.address(best) }
        }
    }

    /** Keeps the saved card's address in step with DHCP and USB tethering. */
    private suspend fun rememberEndpoint(fingerprint: String, endpoint: String) {
        val stored = storedIdentity ?: return
        val updated =
            withContext(engineDispatcher) {
                runCatching { registryUpdateAddress(stored, fingerprint, endpoint) }
                    .onFailure { Log.w("OmamicVM", "endpoint update failed", it) }
                    .getOrNull()
            } ?: return
        storedIdentity = updated
        withContext(Dispatchers.IO) {
            runCatching { identityStore.writeRaw(updated) }
                .onFailure { Log.w("OmamicVM", "identity persist failed", it) }
        }
    }

    private fun reconnect_if_idle(): Boolean {
        if (_view.value.selected == null || _view.value.error != null) return false
        if (_view.value.status?.state != SessionState.IDLE) return false
        connect()
        return true
    }

    private suspend fun usbLoop() {
        while (true) {
            followUsb()
            usbChecks.receive()
            delay(1000)
        }
    }

    private fun followUsb() {
        val fingerprint = _view.value.selected ?: return
        val interfaces = runCatching { UsbRoutes.interfaces() }.getOrDefault(emptyList())
        if (interfaces.isEmpty()) return
        val subnets = UsbRoutes.subnets()
        val known = _view.value.nearby.firstOrNull { it.fingerprint == fingerprint }?.endpoints.orEmpty()
        // NSD already found a USB address; nothing to ask the tether directly.
        if (known.any { endpoint -> subnets.any { it.contains(endpoint) } }) return
        val resolved = UsbMdns.resolve(fingerprint, defaultPort().toInt(), interfaces) ?: return
        onDiscovered(fingerprint, resolved)
    }

    private fun checkUsb() { usbChecks.trySend(Unit) }
}

private fun SessionState.toServiceState(): ServiceState = when (this) {
    SessionState.IDLE -> ServiceState.IDLE
    SessionState.AUTHENTICATED -> ServiceState.CONNECTED
    SessionState.STREAMING -> ServiceState.STREAMING
    SessionState.RECONNECTING -> ServiceState.RECONNECTING
}
