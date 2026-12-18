package audio.omamic

import audio.omamic.native.AudioIntentView
import audio.omamic.native.AudioSettings
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.PairTrust
import audio.omamic.native.PairingRequest
import audio.omamic.native.PairingView
import audio.omamic.native.PhoneEngineInterface
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.Route
import audio.omamic.native.VoiceSettings
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

internal fun emptySnapshot(version: ULong = 0uL) =
    PhoneStateSnapshot(
        version = version,
        selected = null,
        connection = ConnectionView.NoDesktop,
        intent = AudioIntentView.Stopped,
        mic = DirectionView.STOPPED,
        playback = DirectionView.STOPPED,
        pairing = PairingView.Idle,
        saved = emptyList(),
        error = null,
        desktopRoutes = null,
        ownershipOwner = null,
        ownershipGeneration = null,
        audio = null,
        listeningStats = null,
        callbackFrames = null,
        rttMs = null,
        transportDrops = null,
        captureDrops = 0uL,
        microphoneLevel = 0f,
    )

internal class FakePhoneEngine(snapshotValue: PhoneStateSnapshot = emptySnapshot(1uL)) :
    PhoneEngineInterface {
    private val lock = ReentrantLock()
    private val changed = lock.newCondition()
    private var current = snapshotValue
    private var closed = false

    var waitingReaders = 0
        private set

    var snapshotValue: PhoneStateSnapshot
        get() = lock.withLock { current }
        set(value) {
            lock.withLock {
                current = value
                changed.signalAll()
            }
        }

    val pairs = mutableListOf<PairingRequest>()
    val starts = mutableListOf<AudioSettings>()
    val playGains = mutableListOf<Float>()
    val selected = mutableListOf<String>()
    val forgotten = mutableListOf<String>()
    val routes = mutableListOf<Route>()
    val voices = mutableListOf<VoiceSettings>()
    val adverts = mutableListOf<Pair<String, String>>()
    var muted: List<Boolean> = emptyList()
    var stopped = 0
    var connected = 0
    var disconnected = 0
    var confirmed = 0
    var cancelled = 0
    var deviceChanges = 0
    var routeRefreshes = 0
    var snapshotReads = 0
    var shutdowns = 0

    private fun isClosed(): Boolean = lock.withLock { closed }

    override fun pair(target: PairingRequest) {
        if (isClosed()) throw Failure.EngineClosed()
        validatePairing(target)
        pairs.add(target)
    }

    private fun validatePairing(target: PairingRequest) {
        if (!reachableEndpoint(target.endpoint)) {
            throw Failure.Internal("pairing endpoint is not reachable")
        }
        val expected = target.expectedFingerprint?.trim()?.takeIf { it.isNotEmpty() }
        if (expected != null && !isLowerHex(expected, 64)) {
            throw Failure.Internal("invalid pairing fingerprint")
        }
        when (val trust = target.trust) {
            is PairTrust.CameraQr -> {
                if (expected == null) {
                    throw Failure.Internal("camera QR pairing requires a fingerprint")
                }
                if (!isLowerHex(trust.token, 32)) {
                    throw Failure.Internal("invalid pairing token")
                }
            }
            PairTrust.RequireUserConfirm,
            PairTrust.UserTrustedMode -> {}
        }
        if (!validName(target.desktopName)) throw Failure.Internal("invalid desktop name")
        if (!validName(target.phoneName)) throw Failure.Internal("invalid phone name")
    }

    private fun reachableEndpoint(endpoint: String): Boolean {
        val colon = endpoint.lastIndexOf(':')
        if (colon <= 0 || colon == endpoint.length - 1) return false
        val host = endpoint.substring(0, colon)
        val port = endpoint.substring(colon + 1).toIntOrNull() ?: return false
        if (port !in 1..65535) return false
        val parts = host.split('.')
        if (parts.size != 4) return false
        val octets =
            parts.map { part ->
                val value = part.toIntOrNull() ?: return false
                if (value !in 0..255 || part != value.toString()) return false
                value
            }
        if (octets.all { it == 0 }) return false
        if (octets[0] in 224..239) return false
        if (octets.all { it == 255 }) return false
        return true
    }

    private fun isLowerHex(text: String, length: Int): Boolean =
        text.length == length && text.all { it in '0'..'9' || it in 'a'..'f' }

    private fun validName(name: String): Boolean =
        name.isNotEmpty() && name.length <= 64 && name.none { it.isISOControl() }

    override fun confirmPair() {
        if (!isClosed()) confirmed++
    }

    override fun cancelPair() {
        if (!isClosed()) cancelled++
    }

    override fun connect() {
        if (!isClosed()) connected++
    }

    override fun disconnect() {
        if (!isClosed()) disconnected++
    }

    override fun start(settings: AudioSettings) {
        if (!isClosed()) starts.add(settings)
    }

    override fun stop() {
        if (!isClosed()) stopped++
    }

    override fun setMuted(muted: Boolean) {
        if (!isClosed()) this.muted = this.muted + muted
    }

    override fun setPlaybackGain(gain: Float) {
        if (!isClosed()) playGains.add(gain)
    }

    override fun selectDesktop(fingerprint: String) {
        if (!isClosed()) selected.add(fingerprint)
    }

    override fun forgetDesktop(fingerprint: String) {
        if (!isClosed()) forgotten.add(fingerprint)
    }

    override fun applyRoute(route: Route) {
        if (!isClosed()) routes.add(route)
    }

    override fun applyVoice(voice: VoiceSettings) {
        if (!isClosed()) voices.add(voice)
    }

    override fun refreshRoutes() {
        if (!isClosed()) routeRefreshes++
    }

    override fun discoveryAdvert(fingerprint: String, endpoint: String) {
        if (!isClosed()) adverts.add(fingerprint to endpoint)
    }

    override fun audioDevicesChanged() {
        if (!isClosed()) deviceChanges++
    }

    override fun snapshot(): PhoneStateSnapshot {
        snapshotReads++
        return lock.withLock { current }
    }

    override fun nextSnapshot(seenVersion: ULong): PhoneStateSnapshot =
        lock.withLock {
            waitingReaders++
            try {
                while (!closed && current.version <= seenVersion) {
                    changed.await()
                }
                if (closed) throw Failure.EngineClosed()
                current
            } finally {
                waitingReaders--
            }
        }

    override fun microphoneLevel(): Float = 0f

    override fun captureDrops(): ULong = 0uL

    override fun shutdown() {
        lock.withLock {
            if (closed) return
            closed = true
            shutdowns++
            changed.signalAll()
        }
    }
}
