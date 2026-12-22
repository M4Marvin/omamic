package audio.omamic

import android.Manifest
import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.native.AudioIntentView
import audio.omamic.native.AudioSettings
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.PairTrust
import audio.omamic.native.PairingRequest
import audio.omamic.native.PairingView
import audio.omamic.native.PhoneEngine
import audio.omamic.native.PhoneEngineInterface
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.RegistryStorage
import audio.omamic.native.Route
import audio.omamic.native.SavedDesktopView
import audio.omamic.native.Subnet
import audio.omamic.native.VoiceEdit
import audio.omamic.native.VoiceField
import audio.omamic.native.changesAudioPath
import audio.omamic.native.classifyLink
import audio.omamic.native.defaultPort
import audio.omamic.native.preferEndpoints
import audio.omamic.native.voiceApplyEdit
import audio.omamic.native.voiceFromSettings
import audio.omamic.native.voiceRebase
import audio.omamic.native.voiceToSettings
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal fun pairTrust(
    fromCamera: Boolean,
    token: String?,
    fingerprint: String,
    trustedMode: Boolean,
): PairTrust =
    when {
        fromCamera && token != null && fingerprint.length == 64 -> PairTrust.CameraQr(token)
        fingerprint.isBlank() -> PairTrust.RequireUserConfirm
        trustedMode -> PairTrust.UserTrustedMode
        else -> PairTrust.RequireUserConfirm
    }

internal fun effectiveSource(
    requested: Int,
    mic: Boolean,
    playback: Boolean,
    headphones: Boolean,
): Int =
    if (requested == 0 && mic && playback && !headphones) VOICE_RECOGNITION_SOURCE else requested

internal fun reconnectDiscoveryWanted(
    visible: Boolean,
    selected: Boolean,
    state: SessionState?,
): Boolean = selected && (visible || state == SessionState.RECONNECTING)

internal fun screensDiscoveryWanted(visible: Boolean, selected: Boolean): Boolean =
    visible && !selected

internal const val VOICE_RECOGNITION_SOURCE = 6

class SessionController
internal constructor(
    private val app: Application,
    dispatcher: CoroutineDispatcher = Dispatchers.Main.immediate,
    private val engineDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val identityStore: IdentityStore = IdentityStore(app),
    private val engineFactory: (ByteArray?, RegistryStorage) -> PhoneEngineInterface =
        { stored, storage ->
            PhoneEngine(stored, storage)
        },
) {

    private fun phoneDisplayName(): String {
        val clean = Build.MODEL?.trim().orEmpty().filter { !it.isISOControl() }.take(64)
        return clean.ifEmpty { "Android phone" }
    }

    private val rawCaptureSupported: Boolean =
        app.getSystemService(AudioManager::class.java)
            ?.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED) == "true"
    private val preferences = Preferences(app)
    private val mainDispatcher: CoroutineDispatcher = dispatcher
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val _view = MutableStateFlow(UiState())
    internal val view: StateFlow<UiState> = _view.asStateFlow()

    private var engine: PhoneEngineInterface? = null
    private var collectorJob: Job? = null
    private var engineInitRunning = false
    private var closedForTest = false

    private data class PendingStart(
        val token: Long,
        val requested: Settings,
        val routed: Settings,
        val previousUiSettings: Settings,
    )

    private var startToken: Long = 0L
    private var pendingStart: PendingStart? = null
    private var askedNotificationsOnce = false
    private var wasServiceActive = false
    private var awaitingActiveSnapshot = false
    private var trustedMode: Boolean = false
    private var service: SessionService? = null
    internal var localNetworkRationale: ((onAllow: () -> Unit, onDeny: () -> Unit) -> Unit)? = null
    private var visible = false
    private var headphonesConnected = false
    private var lastSent: Settings? = null
    private val prefsMutex = Mutex()
    private val persistIdle = MutableStateFlow(true)
    private var pendingPersists = 0
    private var userEditedSettings = false
    private var userChangedTrusted = false
    private var pendingPairingUri: Pair<String, Boolean>? = null
    private var coldLaunchConnectAttempted = false
    private var sessionStartedAtElapsedMs: Long? = null
    @Volatile
    internal var bootstrapComplete: Boolean = false
        private set

    private fun elapsedRealtimeMs(): Long =
        try {
            SystemClock.elapsedRealtime()
        } catch (_: RuntimeException) {
            System.nanoTime() / 1_000_000L
        }

    private fun updateSessionStart(snapshot: PhoneStateSnapshot): Long? {
        val running = snapshot.mic == DirectionView.RUNNING
        sessionStartedAtElapsedMs =
            when {
                running && sessionStartedAtElapsedMs == null -> elapsedRealtimeMs()
                !running -> null
                else -> sessionStartedAtElapsedMs
            }
        return sessionStartedAtElapsedMs
    }

    private val nsdThread = HandlerThread("omamic-nsd").apply { start() }
    private val nsdHandler = Handler(nsdThread.looper)
    private val screensDiscovery =
        NearbyDiscovery(
            app,
            nsdHandler,
            failed = { reason ->
                scope.launch(mainDispatcher) {
                    _view.value =
                        _view.value.copy(
                            message =
                                UiText(R.string.discovery_unavailable, listOf(reason.resolve(app))),
                            messageKind = NoteKind.DISCOVERY_UNAVAILABLE,
                        )
                }
            },
        ) { nearby ->
            scope.launch { onDiscoveryResults(nearby) }
        }
    private val reconnectDiscovery =
        NearbyDiscovery(app, nsdHandler) { nearby ->
            val selected = _view.value.selected ?: return@NearbyDiscovery
            nearby
                .firstOrNull { it.compatible && it.fingerprint == selected }
                ?.let { scope.launch { onDiscovered(it.fingerprint, it.endpoint) } }
        }

    private val usbScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val usbChecks = Channel<Unit>(Channel.CONFLATED)
    private val usbReceiver =
        object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                checkUsb()
            }
        }

    init {
        headphonesConnected = headphonesPresent()
        PermissionGate.onPermissionOutcome = { granted, localNetwork ->
            if (!granted) {
                _view.value =
                    _view.value.copy(
                        message =
                            UiText(
                                if (localNetwork) R.string.message_local_network_needed
                                else R.string.message_permission_denied
                            ),
                        messageKind =
                            if (localNetwork) NoteKind.LOCAL_NETWORK_NEEDED
                            else NoteKind.PERMISSION_DENIED,
                    )
            }
        }
        PermissionGate.onStartDiscovery = {
            scope.launch {
                startDiscoveryNow()
                syncDiscovery()
            }
        }
        scope.launch { bootstrap() }
        usbScope.launch { usbLoop() }
        val filter =
            IntentFilter().apply {
                addAction("android.net.conn.TETHER_STATE_CHANGED")
                addAction("android.hardware.usb.action.USB_STATE")
            }
        if (Build.VERSION.SDK_INT >= 33) {
            app.registerReceiver(usbReceiver, filter, Context.RECEIVER_EXPORTED)
        } else {
            app.registerReceiver(usbReceiver, filter)
        }
    }

    private suspend fun initEngineAsync() {
        if (engine != null || engineInitRunning) return
        engineInitRunning = true
        try {
            val created: Result<PhoneEngineInterface>? =
                withContext(engineDispatcher) {
                    val loaded =
                        try {
                            identityStore.read()
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            IdentityLoadResult.Unavailable(e)
                        }
                    when (loaded) {
                        is IdentityLoadResult.Loaded ->
                            try {
                                Result.success(
                                    engineFactory(loaded.bytes, identityStore.asRegistryStorage())
                                )
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                Result.failure(e)
                            }
                        IdentityLoadResult.MissingOrCorrupt ->
                            try {
                                Result.success(
                                    engineFactory(null, identityStore.asRegistryStorage())
                                )
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                Result.failure(e)
                            }
                        is IdentityLoadResult.Unavailable -> {
                            Log.w(
                                "OmamicVM",
                                "identity unavailable; keeping identity.gcm",
                                loaded.cause,
                            )
                            null
                        }
                    }
                }
            withContext(mainDispatcher) {
                if (created != null && created.isSuccess) {
                    attachEngine(created.getOrThrow())
                } else {
                    val error = created?.exceptionOrNull()
                    if (error != null && error !is CancellationException) {
                        Log.w("OmamicVM", "engine init failed", error)
                    }
                    engine = null
                    _view.value =
                        _view.value.copy(
                            message = UiText(R.string.identity_unavailable),
                            messageKind = NoteKind.ERROR_TEXT,
                        )
                }
            }
        } finally {
            engineInitRunning = false
        }
    }

    private fun attachEngine(created: PhoneEngineInterface) {
        engine = created
        coldLaunchConnectAttempted = false
        _view.value = _view.value.copy(message = null, messageKind = null)
        if (collectorJob == null) {
            collectorJob = scope.launch { collectSnapshots(created) }
        }
        drainPendingPairingUri()
    }

    private fun drainPendingPairingUri() {
        if (!bootstrapComplete || engine == null) return
        val pending = pendingPairingUri ?: return
        pendingPairingUri = null
        handlePairingUri(pending.first, pending.second)
    }

    fun retryIdentityLoad() {
        if (engine != null || engineInitRunning) return
        _view.value = _view.value.copy(message = null, messageKind = null)
        scope.launch { initEngineAsync() }
    }

    internal fun shutdownEngineForTest() {
        closedForTest = true
        collectorJob?.cancel()
        collectorJob = null
        engine?.shutdown()
        engine = null
    }

    internal fun closeForTest() {
        shutdownEngineForTest()
        runCatching { screensDiscovery.stop() }
        runCatching { reconnectDiscovery.stop() }
        scope.cancel()
        usbScope.cancel()
        nsdThread.quit()
        runCatching { app.unregisterReceiver(usbReceiver) }
        PermissionGate.onPermissionOutcome = null
        PermissionGate.onStartDiscovery = null
        TestControllerCache.clear(app)
    }

    private suspend fun bootstrap() {
        val prefs = withContext(engineDispatcher) { runCatching { preferences.read() }.getOrNull() }
        val trusted =
            withContext(engineDispatcher) {
                runCatching { preferences.trustedMode() }.getOrDefault(false)
            }
        val current = _view.value
        val settings =
            if (userEditedSettings) current.settings.copy(rawSupported = rawCaptureSupported)
            else
                current.settings.copy(
                    source = prefs?.source ?: current.settings.source,
                    playbackGain = prefs?.playbackGain ?: current.settings.playbackGain,
                    rawSupported = rawCaptureSupported,
                )
        val finalTrusted = if (userChangedTrusted) current.trusted else trusted
        trustedMode = finalTrusted
        _view.value = current.copy(settings = settings, trusted = finalTrusted)
        bootstrapComplete = true
        initEngineAsync()
        drainPendingPairingUri()
        syncDiscovery()
    }

    private suspend fun collectSnapshots(active: PhoneEngineInterface) {
        var seen = 0uL
        var backoff = 250L
        var first = true
        while (scope.isActive) {
            val snapshot =
                try {
                    withContext(engineDispatcher) {
                        val snapshot =
                            if (first) {
                                first = false
                                active.snapshot()
                            } else {
                                active.nextSnapshot(seen)
                            }
                        seen = snapshot.version
                        snapshot
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Failure.EngineClosed) {
                    if (engine === active) {
                        engine = null
                        collectorJob = null
                        if (!closedForTest) {
                            lastSent = null
                            pendingStart = null
                            awaitingActiveSnapshot = false
                            startToken++
                            service?.teardownForeground()
                            sessionStartedAtElapsedMs = null
                            _view.value =
                                _view.value.copy(
                                    settings =
                                        _view.value.settings.copy(
                                            mic = false,
                                            playback = false,
                                            muted = false,
                                        ),
                                    message = UiText(R.string.identity_unavailable),
                                    messageKind = NoteKind.ERROR_TEXT,
                                    sessionStartedAtElapsedMs = null,
                                )
                        }
                    }
                    break
                } catch (e: Exception) {
                    Log.w("OmamicVM", "snapshot loop error", e)
                    delay(backoff)
                    backoff = (backoff * 2).coerceAtMost(2000L)
                    continue
                }
            backoff = 250L
            project(snapshot)
        }
    }

    private fun project(snapshot: PhoneStateSnapshot, telemetryOnly: Boolean = false) {
        val previous = _view.value
        if (snapshot.version < previous.version) return
        val startedAt = updateSessionStart(snapshot)
        if (snapshot.version == previous.version) {
            if (!telemetryOnly) return
            _view.value = previous.copy(snapshot = snapshot, sessionStartedAtElapsedMs = startedAt)
            return
        }
        val connected = snapshot.connection is ConnectionView.Connected
        val selectionChanged = previous.snapshot?.selected != snapshot.selected
        var next =
            previous.copy(
                version = snapshot.version,
                snapshot = snapshot,
                ready = true,
                sessionStartedAtElapsedMs = startedAt,
            )
        if (!connected || selectionChanged) {
            next = next.copy(voiceDraft = null, voicePending = emptyList())
        }
        if (connected) {
            snapshot.desktopRoutes?.let { routes ->
                val current = next.voiceDraft ?: voiceFromSettings(routes.voice)
                val rebased = voiceRebase(routes.voice, current, next.voicePending)
                next = next.copy(voiceDraft = rebased.draft, voicePending = rebased.pending)
            }
        }
        _view.value = next
        maybeColdLaunchConnect(snapshot)
        reconcileService(snapshot)
        syncDiscovery()
    }

    private fun maybeColdLaunchConnect(snapshot: PhoneStateSnapshot) {
        if (coldLaunchConnectAttempted || !bootstrapComplete) return
        coldLaunchConnectAttempted = true
        if (snapshot.selected == null) return
        if (snapshot.connection is ConnectionView.Revoked) return
        if (snapshot.connection is ConnectionView.NoDesktop) return
        if (
            snapshot.error is Failure.IdentityChanged || snapshot.error is Failure.ProtocolMismatch
        ) {
            return
        }
        engine?.connect()
    }

    private fun reconcileService(snapshot: PhoneStateSnapshot) {
        val terminal =
            snapshot.connection is ConnectionView.Revoked ||
                snapshot.connection is ConnectionView.NoDesktop
        val intentActive = snapshot.intent !is AudioIntentView.Stopped && !terminal
        val runningMic = snapshot.mic == DirectionView.RUNNING
        val runningPlayback = snapshot.playback == DirectionView.RUNNING
        val nowActive = intentActive || runningMic || runningPlayback
        val shouldHold =
            !terminal &&
                (nowActive || (snapshot.connection is ConnectionView.Reconnecting && intentActive))
        if (shouldHold) service?.holdLocks() else service?.releaseLocks()
        if (nowActive) {
            awaitingActiveSnapshot = false
            val micWanted =
                snapshot.intent is AudioIntentView.MicOnly ||
                    snapshot.intent is AudioIntentView.Duplex
            service?.notify(
                snapshot.toServiceState(),
                runningMic,
                micWanted,
                intentMuted(snapshot),
                runningPlayback,
                desktopLabel(snapshot),
            )
        } else {
            if (awaitingActiveSnapshot && snapshot.error == null) return
            awaitingActiveSnapshot = false
            val noStartInFlight = pendingStart == null
            if ((wasServiceActive || service?.foregroundActive == true) && noStartInFlight) {
                service?.teardownForeground()
            }
            if (
                noStartInFlight &&
                    (_view.value.settings.mic || _view.value.settings.playback || lastSent != null)
            ) {
                _view.value =
                    _view.value.copy(
                        settings =
                            _view.value.settings.copy(mic = false, playback = false, muted = false)
                    )
                lastSent = null
            }
        }
        wasServiceActive = nowActive
    }

    private fun intentMuted(snapshot: PhoneStateSnapshot): Boolean =
        when (val intent = snapshot.intent) {
            is audio.omamic.native.AudioIntentView.MicOnly -> intent.muted
            is audio.omamic.native.AudioIntentView.Duplex -> intent.muted
            else -> false
        }

    private fun desktopLabel(snapshot: PhoneStateSnapshot): String =
        snapshot.selected?.let { fp -> snapshot.saved.firstOrNull { it.fingerprint == fp }?.name }
            ?: (snapshot.connection as? ConnectionView.Connected)?.endpoint.orEmpty()

    internal fun acceptsServiceStart(token: Long): Boolean =
        engine != null && token == startToken && pendingStart?.token == token

    fun onServiceStarted(token: Long, settings: Settings) {
        val active = engine
        val pending = pendingStart
        if (active == null || token != startToken || pending == null || pending.token != token) {
            if (lastSent?.let { it.mic || it.playback } != true) {
                service?.teardownForeground()
            }
            return
        }
        val previousSnapshot = _view.value.snapshot
        val previousActive =
            previousSnapshot?.let {
                it.intent !is AudioIntentView.Stopped ||
                    it.mic == DirectionView.RUNNING ||
                    it.playback == DirectionView.RUNNING
            } == true
        pendingStart = null
        _view.value = _view.value.copy(settings = pending.requested)
        lastSent = settings
        active.start(toAudioSettings(settings))
        awaitingActiveSnapshot = !previousActive
    }

    fun onServiceStartedFailed(token: Long, keepExisting: Boolean = false) {
        val pending = pendingStart
        if (pending?.token == token) {
            pendingStart = null
            awaitingActiveSnapshot = false
            val previous = pending.previousUiSettings
            if (keepExisting) {
                _view.value = _view.value.copy(settings = previous)
            } else {
                _view.value =
                    _view.value.copy(
                        settings = previous.copy(mic = false, playback = false, muted = false)
                    )
                lastSent = null
            }
        }
    }

    fun onServiceStarted(settings: Settings) =
        onServiceStarted(pendingStart?.token ?: startToken, settings)

    fun onServiceStartedFailed(settings: Settings, keepExisting: Boolean = false) =
        onServiceStartedFailed(pendingStart?.token ?: startToken, keepExisting)

    fun onServiceMute() {
        val active = engine ?: return
        val current = _view.value.settings
        if (current.mic) {
            val nextMuted = !current.muted
            _view.value = _view.value.copy(settings = current.copy(muted = nextMuted))
            lastSent = lastSent?.copy(muted = nextMuted)
            active.setMuted(nextMuted)
        }
    }

    fun onAudioDevicesChanged() {
        val active = engine ?: return
        val connected = headphonesPresent()
        active.audioDevicesChanged()
        if (connected == headphonesConnected) return
        headphonesConnected = connected
        val current = _view.value.settings
        if (lastSent?.let { it.mic || it.playback } == true && current.source == 0) {
            val effective = routed(current)
            active.start(toAudioSettings(effective))
            lastSent = effective
        }
    }

    private fun headphonesPresent(): Boolean {
        val outputs =
            app.getSystemService(AudioManager::class.java)
                ?.getDevices(AudioManager.GET_DEVICES_OUTPUTS) ?: return false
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

    private fun toAudioSettings(settings: Settings): AudioSettings =
        AudioSettings(
            mic = settings.mic,
            playback = settings.playback,
            muted = settings.muted,
            playbackGain = settings.playbackGain,
            input = settings.input,
            source = settings.source,
            output = settings.output,
            rawSupported = settings.rawSupported,
            takeover = settings.takeover,
        )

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

    internal val scopeActive: Boolean
        get() = scope.isActive

    internal val serviceAttached: Boolean
        get() = service != null

    private fun startDiscoveryNow() {
        _view.value = _view.value.copy(discovering = true, message = null)
        if (visible && !screensDiscovery.isRunning) screensDiscovery.start()
        else if (!visible) syncDiscovery()
    }

    private fun hasLocalNetworkPermission(): Boolean = !PermissionGate.needsLocalNetwork(app)

    fun visible(value: Boolean) {
        visible = value
        if (value) {
            headphonesConnected = headphonesPresent()
        }
        syncDiscovery()
    }

    fun startDiscovery() {
        fun unavailable() {
            _view.value =
                _view.value.copy(
                    discovering = false,
                    message = UiText(R.string.message_local_network_needed),
                    messageKind = NoteKind.LOCAL_NETWORK_NEEDED,
                )
        }
        fun request() {
            _view.value = _view.value.copy(discovering = true, message = null)
            PermissionGate.request(app, listOf(PermissionGate.LOCAL_NETWORK)) { results ->
                if (results[PermissionGate.LOCAL_NETWORK] == true) {
                    startDiscoveryNow()
                } else {
                    unavailable()
                }
            }
        }
        if (PermissionGate.needsLocalNetwork(app)) {
            val rationale = localNetworkRationale
            if (rationale != null) {
                rationale({ request() }, { unavailable() })
                return
            }
        }
        request()
    }

    fun refreshDiscovery() {
        if (!hasLocalNetworkPermission()) {
            startDiscovery()
            return
        }
        _view.value = _view.value.copy(discovering = true)
        screensDiscovery.start()
    }

    private fun showPairingComputer(name: String) {
        val current = _view.value
        val pairingIdle = current.snapshot?.pairing.let { it == null || it is PairingView.Idle }
        _view.value =
            if (pairingIdle) current.copy(pairingComputer = name, message = null)
            else current.copy(message = null)
    }

    private fun sendPair(request: PairingRequest) {
        val active = engine ?: return
        try {
            active.pair(request)
        } catch (e: Failure) {
            _view.value =
                _view.value.copy(
                    pairingComputer = null,
                    message = e.text(),
                    messageKind = NoteKind.PAIRING_FAILED,
                )
        }
    }

    fun handlePairingUri(rawUri: String, fromCamera: Boolean = false) {
        if (!bootstrapComplete || engine == null) {
            pendingPairingUri = rawUri to fromCamera
            return
        }
        val parsed = PairingUriParser.parse(rawUri) ?: return
        val trust = pairTrust(fromCamera, parsed.token, parsed.fingerprint, trustedMode)
        val name = parsed.name.ifBlank { parsed.endpoint }
        showPairingComputer(name)
        sendPair(
            PairingRequest(
                endpoint = parsed.endpoint,
                expectedFingerprint = parsed.fingerprint.takeIf { it.isNotBlank() },
                desktopName = name,
                phoneName = phoneDisplayName(),
                trust = trust,
            )
        )
    }

    fun pair(computer: Computer) {
        val trust = pairTrust(false, null, computer.fingerprint, trustedMode)
        val desktopName = computer.name.ifBlank { computer.endpoint }
        showPairingComputer(desktopName)
        sendPair(
            PairingRequest(
                endpoint = computer.endpoint,
                expectedFingerprint = computer.fingerprint.takeIf { it.isNotBlank() },
                desktopName = desktopName,
                phoneName = phoneDisplayName(),
                trust = trust,
            )
        )
    }

    fun confirmPair() {
        engine?.confirmPair()
    }

    fun cancelPair() {
        engine?.cancelPair()
        _view.value = _view.value.copy(pairingComputer = null)
    }

    fun select(computer: SavedDesktopView) {
        engine?.selectDesktop(computer.fingerprint)
        _view.value = _view.value.copy(usb = UsbView(), link = Link.NONE)
        syncDiscovery()
    }

    fun connect() {
        engine?.connect()
    }

    fun refreshRoutes() {
        engine?.refreshRoutes()
    }

    fun route(route: Route) {
        engine?.applyRoute(route)
    }

    fun setTrusted(value: Boolean) {
        userChangedTrusted = true
        trustedMode = value
        _view.value = _view.value.copy(trusted = value)
        persist { preferences.writeTrusted(value) }
    }

    private fun voiceFieldOf(edit: VoiceEdit): VoiceField =
        when (edit) {
            is VoiceEdit.Suppression -> VoiceField.SUPPRESSION
            is VoiceEdit.Level -> VoiceField.LEVEL
            is VoiceEdit.HighPass -> VoiceField.HIGH_PASS
            is VoiceEdit.VoiceGate -> VoiceField.VOICE_GATE
            is VoiceEdit.AutoLeveling -> VoiceField.AUTO_LEVELING
            is VoiceEdit.Eq ->
                when (edit.band.toInt() % 3) {
                    0 -> VoiceField.EQ_LOW
                    1 -> VoiceField.EQ_MID
                    else -> VoiceField.EQ_HIGH
                }
        }

    fun voiceEdit(edit: VoiceEdit) {
        val active = engine ?: return
        val currentView = _view.value
        val snapshot = currentView.snapshot ?: return
        if (snapshot.connection !is ConnectionView.Connected) return
        val routes = snapshot.desktopRoutes ?: return
        val current = currentView.voiceDraft ?: voiceFromSettings(routes.voice)
        val applied = voiceApplyEdit(current, edit)
        val pending = (currentView.voicePending + voiceFieldOf(edit)).distinct()
        val rebased = voiceRebase(routes.voice, applied, pending)
        _view.value = currentView.copy(voiceDraft = rebased.draft, voicePending = rebased.pending)
        active.applyVoice(voiceToSettings(rebased.draft))
    }

    fun edit(settings: Settings) {
        userEditedSettings = true
        _view.value = _view.value.copy(settings = settings)
        persistPreferences(settings)
    }

    private fun persist(block: suspend () -> Unit) {
        pendingPersists++
        persistIdle.value = false
        scope.launch {
            try {
                prefsMutex.withLock { withContext(engineDispatcher) { runCatching { block() } } }
            } finally {
                pendingPersists--
                if (pendingPersists == 0) persistIdle.value = true
            }
        }
    }

    internal val persistenceIdle: Boolean
        get() = persistIdle.value

    private fun persistPreferences(settings: Settings) {
        persist { preferences.writeSettings(settings.source, settings.playbackGain) }
    }

    fun applyGains() {
        userEditedSettings = true
        headphonesConnected = headphonesPresent()
        val requested = _view.value.settings
        val routedSettings = routed(requested)
        if (!requested.mic && !requested.playback) {
            engine?.stop()
            lastSent = requested
            service?.teardownForeground()
            persistPreferences(requested)
            return
        }
        val active = lastSent?.let { it.mic || it.playback } == true
        if (!active) {
            persistPreferences(requested)
            return
        }
        val previous = lastSent
        if (
            previous != null &&
                !changesAudioPath(toAudioSettings(previous), toAudioSettings(routedSettings))
        ) {
            engine?.setPlaybackGain(routedSettings.playbackGain)
            lastSent = previous.copy(playbackGain = routedSettings.playbackGain)
        } else {
            engine?.start(toAudioSettings(routedSettings))
            lastSent = routedSettings
        }
        persistPreferences(requested)
    }

    fun stop() {
        startToken++
        pendingStart = null
        awaitingActiveSnapshot = false
        val current = _view.value.settings
        val stopped = current.copy(mic = false, playback = false, muted = false)
        sessionStartedAtElapsedMs = null
        _view.value = _view.value.copy(settings = stopped, sessionStartedAtElapsedMs = null)
        lastSent = null
        engine?.stop()
        service?.teardownForeground()
        syncDiscovery()
    }

    private fun beginServiceStart(next: Settings) {
        val token = ++startToken
        val routedNext = routed(next)
        pendingStart =
            PendingStart(
                token = token,
                requested = next,
                routed = routedNext,
                previousUiSettings = _view.value.settings,
            )
        serviceStart(routedNext, token)
    }

    fun start(
        mic: Boolean = _view.value.settings.mic,
        playback: Boolean = _view.value.settings.playback,
        takeover: ULong? = null,
    ) {
        val current = _view.value
        val nextMuted =
            when {
                !mic -> false
                !current.settings.mic -> false
                else -> current.settings.muted
            }
        val next =
            current.settings.copy(
                mic = mic,
                playback = playback,
                muted = nextMuted,
                takeover = takeover,
            )
        authorize(next)
    }

    fun authorize(settings: Settings?) {
        userEditedSettings = true
        val next = (settings ?: _view.value.settings).copy(rawSupported = rawCaptureSupported)
        if (engine == null) {
            if (_view.value.message == null) {
                _view.value =
                    _view.value.copy(
                        message = UiText(R.string.identity_unavailable),
                        messageKind = NoteKind.ERROR_TEXT,
                    )
            }
            return
        }
        headphonesConnected = headphonesPresent()

        if (!next.mic && !next.playback) {
            edit(next)
            applyGains()
            return
        }
        var askNotifications = false
        val needed = buildList {
            if (
                next.mic &&
                    app.checkSelfPermission(Manifest.permission.RECORD_AUDIO) !=
                        PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.RECORD_AUDIO)
            }
            if (
                Build.VERSION.SDK_INT >= 33 &&
                    !askedNotificationsOnce &&
                    app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                        PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.POST_NOTIFICATIONS)
                askNotifications = true
            }
        }
        if (askNotifications) askedNotificationsOnce = true
        if (needed.isNotEmpty()) {
            val requested =
                (if (next.mic) listOf(Manifest.permission.RECORD_AUDIO) else emptyList()) + needed
            PermissionGate.request(app, requested.distinct()) { results ->
                if (!next.mic || results[Manifest.permission.RECORD_AUDIO] == true) {
                    beginServiceStart(next)
                } else {
                    _view.value =
                        _view.value.copy(
                            settings = _view.value.settings.copy(mic = false),
                            message = UiText(R.string.message_permission_denied),
                            messageKind = NoteKind.PERMISSION_DENIED,
                        )
                }
            }
            return
        }
        beginServiceStart(next)
    }

    fun forget(fingerprint: String) {
        if (fingerprint.isBlank()) return
        val activeEngine = engine
        val isSelected = fingerprint == _view.value.selected
        if (isSelected) {
            val current = _view.value.settings
            val active =
                current.mic ||
                    current.playback ||
                    _view.value.microphoneRunning ||
                    _view.value.listeningRunning ||
                    lastSent?.let { it.mic || it.playback } == true
            startToken++
            pendingStart = null
            awaitingActiveSnapshot = false
            sessionStartedAtElapsedMs = null
            _view.value =
                _view.value.copy(
                    settings = current.copy(mic = false, playback = false, muted = false),
                    pairingComputer = null,
                    voiceDraft = null,
                    voicePending = emptyList(),
                    usb = UsbView(),
                    link = Link.NONE,
                    sessionStartedAtElapsedMs = null,
                )
            lastSent = null
            if (active) activeEngine?.stop()
            service?.teardownForeground()
        }
        activeEngine?.forgetDesktop(fingerprint)
        if (isSelected) syncDiscovery()
    }

    fun forget() {
        val selected = _view.value.selected ?: return
        forget(selected)
    }

    fun refreshReadings() {
        val active = engine ?: return
        scope.launch {
            val snapshot =
                withContext(engineDispatcher) { runCatching { active.snapshot() }.getOrNull() }
                    ?: return@launch
            if (snapshot.version >= _view.value.version) {
                project(snapshot, telemetryOnly = snapshot.version == _view.value.version)
            }
        }
    }

    fun microphoneLevel(): Float? =
        engine?.let { active -> runCatching { active.microphoneLevel() }.getOrNull() }

    private fun serviceStart(settings: Settings, token: Long) {
        val intent =
            Intent(app, SessionService::class.java)
                .setAction(SessionService.START)
                .putExtra("settings", settings.toBundle())
                .putExtra(SessionService.EXTRA_START_TOKEN, token)
        if (Build.VERSION.SDK_INT >= 26) app.startForegroundService(intent)
        else app.startService(intent)
    }

    private fun currentSubnets(): List<Subnet> =
        UsbRoutes.subnets().map { Subnet(it.address.toUInt(), it.prefixLength.toUByte()) }

    private fun preferred(
        endpoints: List<String>,
        subnets: List<Subnet> = currentSubnets(),
    ): List<String> = preferEndpoints(endpoints.distinct(), subnets)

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
        val current = _view.value
        val compatible = computers.filter { it.compatible() }
        val incompatible = computers.filterNot { it.compatible() }
        _view.value =
            current.copy(nearby = compatible, incompatible = incompatible, discovering = false)
        val saved = current.saved.map { it.fingerprint }.toSet()
        for (computer in compatible) {
            if (computer.fingerprint in saved) {
                val best = preferred(computer.endpoints + computer.endpoint, subnets).firstOrNull()
                if (best != null) engine?.discoveryAdvert(computer.fingerprint, best)
            }
        }
        if (visible) {
            syncDiscovery()
        } else {
            val selected = _view.value.selected != null
            val state = _view.value.state
            if (reconnectDiscoveryWanted(false, selected, state)) reconnectDiscovery.start()
            else reconnectDiscovery.stop()
        }
    }

    private fun syncDiscovery() {
        if (!hasLocalNetworkPermission()) {
            screensDiscovery.stop()
            reconnectDiscovery.stop()
            if (_view.value.discovering) _view.value = _view.value.copy(discovering = false)
            return
        }
        val selected = _view.value.selected != null
        val state = _view.value.state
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
        val active = engine ?: return
        val current = _view.value
        if (fingerprint != current.selected) return
        val known = current.nearby.filter { it.fingerprint == fingerprint }.flatMap { it.endpoints }
        val subnets = currentSubnets()
        val best = preferred(listOf(endpoint) + known, subnets).firstOrNull() ?: endpoint
        _view.value =
            current.copy(
                usb = UsbView(subnets, UsbEndpoint(fingerprint, best)),
                link = classifyLink(subnets, best),
            )
        active.discoveryAdvert(fingerprint, best)
    }

    private suspend fun usbLoop() {
        while (true) {
            try {
                followUsb()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w("OmamicVM", "USB discovery check failed", e)
            }
            usbChecks.receive()
            delay(MotionTokens.clockTickMillis)
        }
    }

    private suspend fun followUsb() {
        val current = withContext(mainDispatcher) { _view.value }
        val fingerprint = current.selected ?: return
        val interfaces = runCatching { UsbRoutes.interfaces() }.getOrDefault(emptyList())
        if (interfaces.isEmpty()) return
        val subnets = UsbRoutes.subnets()
        val known =
            current.nearby.firstOrNull { it.fingerprint == fingerprint }?.endpoints.orEmpty()

        if (known.any { endpoint -> subnets.any { it.contains(endpoint) } }) return
        val resolved = UsbMdns.resolve(fingerprint, defaultPort().toInt(), interfaces) ?: return
        withContext(mainDispatcher) { onDiscovered(fingerprint, resolved) }
    }

    private fun checkUsb() {
        usbChecks.trySend(Unit)
    }
}

private fun PhoneStateSnapshot.toServiceState(): ServiceState =
    when {
        connection is ConnectionView.Reconnecting -> ServiceState.RECONNECTING
        connection is ConnectionView.Connected &&
            (mic == DirectionView.RUNNING || playback == DirectionView.RUNNING) ->
            ServiceState.STREAMING
        connection is ConnectionView.Connected -> ServiceState.CONNECTED
        else -> ServiceState.IDLE
    }
