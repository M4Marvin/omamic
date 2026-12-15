package audio.omamic

import android.content.Context
import android.content.res.Configuration
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import audio.omamic.native.AudioInfo
import audio.omamic.native.ConnectionView
import audio.omamic.native.DesktopRoutesView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.PairingView as NativePairingView
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.SavedDesktopView
import audio.omamic.native.Subnet
import audio.omamic.native.VoiceDraft
import audio.omamic.native.VoiceField
import audio.omamic.native.protocolVersion

typealias SavedComputer = SavedDesktopView

/** Shell-facing audio options; converted to the native `AudioSettings` at the engine seam. */
data class Settings(
    val mic: Boolean = false,
    val playback: Boolean = false,
    val muted: Boolean = false,
    val playbackGain: Float = 1f,
    val input: Int = 0,
    val source: Int = 0,
    val output: Int = 0,
    val rawSupported: Boolean = false,
    val takeover: ULong? = null,
)

internal enum class SessionState {
    IDLE,
    AUTHENTICATED,
    STREAMING,
    RECONNECTING,
}

internal class Snapshot(private val ui: UiState) {
    val state: SessionState
        get() = ui.state

    val connected: Boolean
        get() = ui.connected

    val endpoint: String?
        get() = ui.endpoint

    val revoked: Boolean
        get() = ui.revoked

    val owner: String?
        get() = ui.owner

    val generation: ULong
        get() = ui.generation

    val inUse: Boolean
        get() = ui.inUse

    val routes: DesktopRoutesView?
        get() = ui.snapshot?.desktopRoutes

    val audio: AudioInfo?
        get() = ui.snapshot?.audio

    val rttMs: Double?
        get() = ui.snapshot?.rttMs

    val transportDrops: ULong?
        get() = ui.snapshot?.transportDrops

    fun running(index: Int): Boolean = if (index == 0) ui.microphoneRunning else ui.listeningRunning

    fun error(index: Int): FailureSurface? =
        (if (index == 0) ui.microphoneError else ui.listeningError)?.let {
            failureSurface(it, index, ui.desktop)
        }

    fun errorDetail(index: Int): String? =
        (if (index == 0) ui.microphoneError else ui.listeningError)?.let { failureDetail(it) }
}

internal data class UiState(
    val version: ULong = 0uL,
    val ready: Boolean = false,
    val settings: Settings = Settings(),
    val snapshot: PhoneStateSnapshot? = null,
    val nearby: List<Computer> = emptyList(),
    val incompatible: List<Computer> = emptyList(),
    val pairingComputer: String? = null,
    val trusted: Boolean = false,
    val discovering: Boolean = false,
    val quiet: Boolean = false,
    val usb: UsbView = UsbView(),
    val link: Link = Link.NONE,
    val voiceDraft: VoiceDraft? = null,
    val voicePending: List<VoiceField> = emptyList(),
    val message: UiText? = null,
    val messageKind: NoteKind? = null,
) {
    companion object {
        fun empty() = UiState()
    }

    val state: SessionState
        get() =
            when (snapshot?.connection) {
                is ConnectionView.Reconnecting -> SessionState.RECONNECTING
                is ConnectionView.Connected ->
                    if (microphoneRunning || listeningRunning) SessionState.STREAMING
                    else SessionState.AUTHENTICATED
                else -> SessionState.IDLE
            }

    val connected: Boolean
        get() = snapshot?.connection is ConnectionView.Connected

    val pending: Boolean
        get() = snapshot?.connection is ConnectionView.Connecting

    val audioPending: Boolean
        get() =
            snapshot?.mic == DirectionView.STARTING || snapshot?.playback == DirectionView.STARTING

    val error: Failure?
        get() = snapshot?.error

    val microphoneError: Failure?
        get() = directionError(0)

    val listeningError: Failure?
        get() = directionError(1)

    val microphoneRunning: Boolean
        get() = snapshot?.mic == DirectionView.RUNNING

    val listeningRunning: Boolean
        get() = snapshot?.playback == DirectionView.RUNNING

    val revoked: Boolean
        get() = snapshot?.connection == ConnectionView.Revoked

    val owner: String?
        get() = snapshot?.ownershipOwner

    val generation: ULong
        get() = snapshot?.ownershipGeneration ?: 0uL

    val inUse: Boolean
        get() = connected && !owner.isNullOrBlank()

    val endpoint: String?
        get() =
            (snapshot?.connection as? ConnectionView.Connected)?.endpoint?.takeIf {
                it.isNotEmpty()
            }

    val paired: Boolean
        get() = selected != null

    val saved: List<SavedDesktopView>
        get() = snapshot?.saved.orEmpty()

    val selected: String?
        get() = snapshot?.selected

    val desktop: String?
        get() = selected?.let { fp -> saved.firstOrNull { it.fingerprint == fp }?.name } ?: endpoint

    val desktopString: String
        get() = desktop ?: ""

    val selectedOnUsb: Boolean
        get() = usb.endpoint?.fingerprint == selected

    val pairingName: String?
        get() =
            pairingComputer?.takeIf {
                val pairing = snapshot?.pairing
                pairing != null && pairing !is NativePairingView.Idle
            }

    val pairingCode: String?
        get() =
            when (val pairing = snapshot?.pairing) {
                is NativePairingView.AwaitingApproval -> pairing.code
                is NativePairingView.Confirming -> pairing.code
                else -> null
            }

    val pairingConfirm: Boolean
        get() = snapshot?.pairing is NativePairingView.Confirming

    val session: SessionStatus
        get() = SessionStatus(this)

    private fun directionError(index: Int): Failure? {
        val failure = snapshot?.error ?: return null
        val view = if (index == 0) snapshot.mic else snapshot.playback
        if (view != DirectionView.ERROR) return null
        return when (failure) {
            is Failure.AudioFault ->
                if ((failure.stream == "mic") == (index == 0)) failure else null
            is Failure.ComputerRefused -> failure
            else -> null
        }
    }
}

internal class SessionStatus(private val ui: UiState) {
    val settings: Settings
        get() = ui.settings

    val pending: Boolean
        get() = ui.pending

    val audioPending: Boolean
        get() = ui.audioPending

    val error: FailureSurface?
        get() = ui.error?.let { failureSurface(it, host = ui.desktop) }

    val directionErrors: List<FailureSurface?>
        get() =
            listOf(
                ui.microphoneError?.let { failureSurface(it, 0, ui.desktop) },
                ui.listeningError?.let { failureSurface(it, 1, ui.desktop) },
            )
}

internal enum class ServiceState {
    IDLE,
    CONNECTED,
    STREAMING,
    RECONNECTING,
}

internal fun UiStateInit(): UiState = UiState()

data class Computer(
    val name: String,
    val fingerprint: String,
    val endpoint: String,
    val endpoints: List<String>,
    val version: String,
)

internal fun Computer.compatible(): Boolean = version == protocolVersion().toString()

internal fun Computer.newer(): Boolean =
    version.toIntOrNull()?.let { it > protocolVersion().toInt() } ?: false

@Composable
internal fun routeDescription(inventory: DesktopRoutesView): String =
    when (val name = inventory.effectiveRoute) {
        null ->
            inventory.resolved?.let { resolved ->
                val label =
                    inventory.endpoints
                        .firstOrNull { it.name == resolved }
                        ?.let { formatSinkTitle(it.label) } ?: resolved
                stringResource(R.string.route_default, label)
            } ?: stringResource(R.string.route_default_unavailable)
        else -> {
            val label =
                inventory.endpoints
                    .firstOrNull { it.name == name }
                    ?.let { formatSinkTitle(it.label) } ?: name
            if (inventory.resolved == name) label
            else stringResource(R.string.route_disconnected, label)
        }
    }

internal data class DiagnosticSection(val title: String, val rows: List<Pair<String, String>>)

private val sinkBoilerplate =
    listOf("High Definition Audio Controller", "Digital Stereo", "Analog Stereo")

internal fun formatSinkName(raw: String): Pair<String, String?> {
    val bracket = Regex("\\[([^\\]]+)]")
    val subtitle = bracket.find(raw)?.groupValues?.get(1)?.trim()?.takeIf { it.isNotEmpty() }
    var title = raw.replace(bracket, " ")
    sinkBoilerplate.forEach { title = title.replace(it, " ", ignoreCase = true) }
    title = title.replace(Regex("\\s+"), " ").trim()
    if (title.isEmpty()) return raw.trim() to subtitle
    return title to subtitle
}

internal fun formatSinkTitle(raw: String): String = formatSinkName(raw).first

internal data class UsbView(val subnets: List<Subnet>? = null, val endpoint: UsbEndpoint? = null)

internal data class UsbEndpoint(val fingerprint: String, val endpoint: String)

internal enum class NoteKind {
    PAIRED_WITH,
    PAIRING_CANCELLED,
    PAIRING_FAILED,
    COMPUTER_FORGOTTEN,
    COMPUTER_FORGET_FAILED,
    COMPUTER_SELECT_FAILED,
    SERVICE_STOPPED,
    DEVICE_DISCONNECTED,
    DIRECTIONS_STOPPED,
    PERMISSION_DENIED,
    LOCAL_NETWORK_NEEDED,
    MESSAGE_PAIR_FIRST,
    DISCOVERY_UNAVAILABLE,
    DISCOVERY_FAILED,
    ADDRESS_TIMED_OUT,
    ADDRESS_FAILED,
    ADDRESS_UNAVAILABLE,
    ADDRESS_UNAVAILABLE_CODE,
    ERROR_TEXT,
}

internal data class Note(val kind: NoteKind, val detail: String? = null)

internal fun Context.inEnglish(): Context =
    createConfigurationContext(
        android.content.res.Configuration(resources.configuration).apply {
            setLocale(java.util.Locale.ENGLISH)
        }
    )

internal fun diagnosticText(sections: List<DiagnosticSection>): String =
    sections.joinToString("\n") { section ->
        section.title + section.rows.joinToString("") { (label, value) -> "\n  $label: $value" }
    }

internal fun diagnostics(context: Context, ui: UiState, status: Snapshot): List<DiagnosticSection> {
    val stateLabel =
        if (status.connected) context.getString(R.string.status_connected)
        else context.getString(R.string.status_offline)
    return listOf(
        DiagnosticSection(
            context.getString(R.string.diagnostics_connection),
            listOf(context.getString(R.string.diagnostics_status) to stateLabel),
        )
    )
}

internal fun recordingModeDescription(context: Context, selected: Int, status: Snapshot): String =
    ""

internal fun voiceRuntimeDescription(status: Snapshot): UiText? = null
