package audio.omamic

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import audio.omamic.native.Computer
import audio.omamic.native.Engine
import audio.omamic.native.Link
import audio.omamic.native.Pairing
import audio.omamic.native.PairingState
import audio.omamic.native.Route
import audio.omamic.native.SavedComputer
import audio.omamic.native.Settings
import audio.omamic.native.SessionState
import audio.omamic.native.Status
import audio.omamic.native.Subnet
import audio.omamic.native.VoiceEdit
import audio.omamic.native.VoiceSettings
import audio.omamic.native.VoiceField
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
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.net.InetSocketAddress
import java.net.SocketAddress

class SessionViewModel(application: Application) : AndroidViewModel(application) {
    companion object {
        @Volatile var instance: SessionViewModel? = null
        @Volatile var service: SessionService? = null
    }

    private val app = application
    private val identityStore = IdentityStore(application)
    private val preferences = Preferences(application)
    private val scope = viewModelScope

    private val _view = MutableStateFlow(UiState.empty())
    internal val view: StateFlow<UiState> = _view.asStateFlow()

    private var engine: Engine? = null
    private var pairing: Pairing? = null
    private var storedIdentity: ByteArray? = null
    private var trustedMode: Boolean = false
    private var service: SessionService? = null

    private val nsdThread = HandlerThread("omamic-nsd").apply { start() }
    private val nsdHandler = Handler(nsdThread.looper)
    private val screensDiscovery =
        NearbyDiscovery(application, nsdHandler, failed = { reason ->
            _view.value = _view.value.copy(message = UiText(R.string.discovery_unavailable, listOf(reason.resolve(application))), messageKind = NoteKind.DISCOVERY_UNAVAILABLE)
        }) { nearby ->
            scope.launch { onDiscoveryResults(nearby) }
        }
    private val reconnectDiscovery =
        NearbyDiscovery(application, nsdHandler) { nearby ->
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
        instance = this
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
            application.registerReceiver(usbReceiver, filter, Context.RECEIVER_EXPORTED)
        } else {
            application.registerReceiver(usbReceiver, filter)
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
            scope.launch { runCatching { engine?.applySettings(_view.value.settings) } }
        }
    }

    fun onDevicesRemoved(ids: List<Int>) {
        // Simplified: no-op for now.
    }

    override fun onCleared() {
        super.onCleared()
        usbScope.cancel()
        runCatching { nsdThread.quitSafely() }
        PermissionGate.onPermissionOutcome = null
        PermissionGate.onStartDiscovery = null
    }

    fun setService(s: SessionService?) { service = s }

    private suspend fun bootstrap() {
        withContext(Dispatchers.IO) {
            val stored = identityStore.readRaw()
            if (stored == null) {
                val fresh = registryCreate()
                identityStore.writeRaw(fresh)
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
        val prefs = withContext(Dispatchers.IO) { preferences.load() }
        _view.value = _view.value.copy(
            settings = _view.value.settings.copy(
                source = prefs.source ?: _view.value.settings.source,
                playbackGain = prefs.playbackGain ?: _view.value.settings.playbackGain,
                reconnect = prefs.reconnect ?: _view.value.settings.reconnect,
            ),
            trusted = prefs.trusted ?: false,
        )
        trustedMode = _view.value.trusted
        if (_view.value.paired) startDiscoveryNow()
    }

    private fun startDiscoveryNow() {
        _view.value = _view.value.copy(discovering = true, message = null)
        screensDiscovery.start()
    }

    fun visible(value: Boolean) {
        if (value && reconnect_if_idle()) {
            screensDiscovery.start()
        }
    }

    fun startDiscovery() {
        _view.value = _view.value.copy(discovering = true, message = null)
        PermissionGate.ask(false, false, true, app)
    }

    fun refreshDiscovery() {
        _view.value = _view.value.copy(discovering = true)
        screensDiscovery.start()
    }

    fun handlePairingUri(rawUri: String) {
        val parsed = PairingUriParser.parse(rawUri) ?: return
        pair(
            Computer(
                name = parsed.name,
                fingerprint = parsed.fingerprint,
                endpoint = parsed.endpoint,
                endpoints = listOf(parsed.endpoint),
                version = audio.omamic.native.protocolVersion().toString(),
            ),
            trusted = true,
        )
    }

    fun pair(computer: Computer) {
        pair(computer, trusted = computer.fingerprint.length == 64)
    }

    fun pair(computer: Computer, trusted: Boolean) {
        val stored = storedIdentity ?: return
        val identity = runCatching { registryPhone(stored) }.getOrNull() ?: return
        pairing?.cancel()
        _view.value = _view.value.copy(pairing = PairingView(computer.name, null, false), message = null)
        val session = runCatching {
            Pairing(identity, computer.endpoint, computer.fingerprint, computer.name, trusted)
        }.getOrElse {
            _view.value = _view.value.copy(pairing = null)
            return
        }
        pairing = session
        scope.launch(kotlinx.coroutines.Dispatchers.IO) {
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

    fun confirmPair() { pairing?.confirm() }
    fun cancelPair() { pairing?.cancel(); _view.value = _view.value.copy(pairing = null) }

    fun select(computer: SavedComputer) {
        val stored = storedIdentity ?: return
        runCatching { registrySelect(stored, computer.fingerprint) }.onSuccess { updated ->
            storedIdentity = updated
            identityStore.writeRaw(updated)
            _view.value = _view.value.copy(selected = computer.fingerprint, paired = true, desktop = computer.endpoint.toString())
            connect()
        }
    }

    fun connect() {
        val stored = storedIdentity ?: return
        val identity = runCatching { registryPhone(stored) }.getOrNull() ?: return
        if (engine == null) {
            engine = Engine(identity)
            statusLoop(engine!!)
        }
        scope.launch {
            runCatching { engine?.connect() }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
    }

    fun refreshRoutes() {
        scope.launch {
            runCatching { engine?.refreshRoutes() }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
    }

    fun route(revision: ULong, route: Route) {
        scope.launch {
            runCatching { engine?.route(revision, route) }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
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
        scope.launch(Dispatchers.IO) {
            runCatching { engine?.setVoice(revision, settings) }
                .getOrNull()
                ?.let { update -> applyStatus(update.status) }
        }
    }

    fun edit(settings: Settings) {
        _view.value = _view.value.copy(settings = settings)
        scope.launch { withContext(Dispatchers.IO) { preferences.write(settings.source, settings.playbackGain, settings.reconnect, null) } }
    }

    fun applyGains() {
        val settings = _view.value.settings
        scope.launch {
            ensureEngine()
            runCatching { engine?.applySettings(settings) }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
    }

    fun stop() {
        val current = _view.value.settings
        val stopped = current.copy(mic = false, playback = false, muted = false)
        _view.value = _view.value.copy(settings = stopped)
        scope.launch {
            ensureEngine()
            runCatching { engine?.applySettings(stopped) }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
    }

    fun authorize(settings: Settings?) {
        val current = _view.value.settings
        if (settings != null && !settings.mic && !settings.playback) {
            edit(settings)
            applyGains()
            return
        }
        val next = settings ?: current
        _view.value = _view.value.copy(settings = next)
        ensureEngine()
        scope.launch {
            runCatching { engine?.applySettings(next) }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
        // start service
        serviceStart(next)
    }

    fun forget() {
        val selected = _view.value.selected ?: return
        val stored = storedIdentity ?: return
        runCatching { registryForget(stored, selected) }.onSuccess { updated ->
            storedIdentity = updated
            identityStore.writeRaw(updated)
        }
        _view.value = _view.value.copy(selected = null, paired = false, desktop = null, settings = _view.value.settings.copy(mic = false, playback = false))
    }

    fun refreshReadings() {
        scope.launch {
            val e = engine ?: return@launch
            runCatching { e.status() }.getOrNull()?.let { update -> applyStatus(update.status) }
        }
    }

    fun microphoneLevel(): Float? = engine?.microphoneLevel()

    private fun ensureEngine() {
        if (engine == null) connect()
    }

    private fun serviceStart(settings: Settings) {
        val intent = Intent(app, SessionService::class.java).setAction(SessionService.START).putExtra("settings", settings.toBundle())
        if (Build.VERSION.SDK_INT >= 26) app.startForegroundService(intent) else app.startService(intent)
    }

    private fun applyStatus(status: Status) {
        val desired = status.desired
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
        if (status.microphone.running || status.listening.running || status.state == SessionState.RECONNECTING) {
            service?.holdLocks()
        } else {
            service?.releaseLocks()
        }
        if (desired.mic || desired.playback) {
            service?.notify(status.state.toServiceState(), status.microphone.running, desired.muted, status.listening.running, _view.value.desktop ?: "")
        }
        if (!desired.mic && !desired.playback && (_view.value.settings.mic || _view.value.settings.playback)) {
            service?.removeForeground()
            engine?.stop()
        }
    }

    private fun statusLoop(engine: Engine) {
        scope.launch {
            var seen = 0uL
            while (isActive) {
                val update = try { withContext(Dispatchers.IO) { engine.changes(seen) } } catch (e: Exception) { break }
                seen = update.version
                applyStatus(update.status)
            }
        }
    }

    private suspend fun onPermissionOutcome(granted: Boolean, localNetwork: Boolean) {
        // Simplified: permission results are reflected by service/engine calls.
    }

    private fun onDiscoveryResults(nearby: List<NearbyComputer>) {
        val computers = nearby.map { Computer(it.name, it.fingerprint, it.endpoint, it.endpoints, it.version) }
        _view.value = _view.value.copy(
            nearby = computers,
            incompatible = nearby.filter { !it.compatible }.map { Computer(it.name, it.fingerprint, it.endpoint, it.endpoints, it.version) },
            discovering = false,
        )
    }

    private fun onDiscovered(fingerprint: String, endpoint: String) {
        // simplified
    }

    private fun reconnect_if_idle(): Boolean = false

    private suspend fun usbLoop() {
        while (true) {
            followUsb()
            usbChecks.receive()
            delay(1000)
        }
    }

    private fun followUsb() {
        // simplified: no-op for now
    }

    private fun checkUsb() { usbChecks.trySend(Unit) }
}

private fun SessionState.toServiceState(): ServiceState = when (this) {
    SessionState.IDLE -> ServiceState.IDLE
    SessionState.AUTHENTICATED -> ServiceState.CONNECTED
    SessionState.STREAMING -> ServiceState.STREAMING
    SessionState.RECONNECTING -> ServiceState.RECONNECTING
}
