package audio.omamic

import android.content.Context
import android.content.res.Configuration
import android.os.Build
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import audio.omamic.native.*
import audio.omamic.native.AudioInfo
import audio.omamic.native.Computer
import audio.omamic.native.DesktopRoutes
import audio.omamic.native.Link
import audio.omamic.native.Route
import audio.omamic.native.SessionState
import audio.omamic.native.Status
import audio.omamic.native.VoiceRuntime
import java.util.Locale

internal class Snapshot(private val ui: UiState) {
    val status: Status? = ui.status
    val state: SessionState = ui.state
    val connected: Boolean = ui.connected
    val endpoint: String? = ui.endpoint
    val reconnectAllowed: Boolean = ui.reconnectAllowed
    val revoked: Boolean = ui.revoked
    val owner: String? = ui.owner
    val generation: ULong = ui.generation
    val owned: Boolean = ui.owned
    val inUse: Boolean = ui.inUse
    val routes: DesktopRoutes? = ui.status?.desktopRoutes
    val audio: AudioInfo? = ui.status?.audio

    fun running(index: Int): Boolean =
        if (index == 0) ui.microphoneRunning else ui.listeningRunning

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
    val status: Status? = null,
    val state: SessionState = SessionState.IDLE,
    val connected: Boolean = false,
    val pending: Boolean = false,
    val audioPending: Boolean = false,
    val error: Failure? = null,
    val microphoneError: Failure? = null,
    val listeningError: Failure? = null,
    val microphoneRunning: Boolean = false,
    val listeningRunning: Boolean = false,
    val revoked: Boolean = false,
    val reconnectAllowed: Boolean = true,
    val inUse: Boolean = false,
    val owner: String? = null,
    val generation: ULong = 0uL,
    val owned: Boolean = false,
    val endpoint: String? = null,
    val paired: Boolean = false,
    val desktop: String? = null,
    val saved: List<SavedComputer> = emptyList(),
    val selected: String? = null,
    val nearby: List<Computer> = emptyList(),
    val incompatible: List<Computer> = emptyList(),
    val pairing: PairingView? = null,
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
    val session = SessionStatus(this)
    val desktopString: String = desktop ?: ""
    val selectedOnUsb: Boolean = usb.endpoint?.fingerprint == selected
    val pairingName: String? get() = pairing?.name
    val pairingCode: String? get() = pairing?.code
    val pairingConfirm: Boolean get() = pairing?.confirm ?: false
    companion object {
        fun empty() = UiState()
    }
}

internal class SessionStatus(private val ui: UiState) {
    val settings: Settings = ui.settings
    val status: Status? = ui.status
    val pending: Boolean = ui.pending
    val audioPending: Boolean = ui.audioPending
    val error: FailureSurface? = ui.error?.let { failureSurface(it, host = ui.desktop) }
    val directionErrors: List<FailureSurface?> =
        listOf(
            ui.microphoneError?.let { failureSurface(it, 0, ui.desktop) },
            ui.listeningError?.let { failureSurface(it, 1, ui.desktop) },
        )
}

internal enum class ServiceState { IDLE, CONNECTED, STREAMING, RECONNECTING }

internal fun UiStateInit(): UiState = UiState()

internal fun Computer.compatible(): Boolean = version == protocolVersion().toString()

internal fun Computer.newer(): Boolean =
    version.toIntOrNull()?.let { it > protocolVersion().toInt() } ?: false

@Composable
internal fun routeDescription(route: Route?, inventory: DesktopRoutes): String =
    when (route) {
        null -> stringResource(R.string.unavailable)
        is Route.Mirror -> {
            val name = route.name
            if (name == null) {
                inventory.resolved?.let { resolved ->
                    val label =
                        inventory.endpoints.firstOrNull { it.name == resolved }
                            ?.let { formatSinkTitle(it.label) } ?: resolved
                    stringResource(R.string.route_default, label)
                } ?: stringResource(R.string.route_default_unavailable)
            } else {
                val label =
                    inventory.endpoints.firstOrNull { it.name == name }
                        ?.let { formatSinkTitle(it.label) } ?: name
                if (inventory.resolved == name) label
                else stringResource(R.string.route_disconnected, label)
            }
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

internal data class PairingView(val name: String, val code: String?, val confirm: Boolean)

internal enum class NoteKind {
    PAIRED_WITH, PAIRING_CANCELLED, PAIRING_FAILED, COMPUTER_FORGOTTEN,
    COMPUTER_FORGET_FAILED, COMPUTER_SELECT_FAILED, SERVICE_STOPPED,
    DEVICE_DISCONNECTED, DIRECTIONS_STOPPED, PERMISSION_DENIED,
    LOCAL_NETWORK_NEEDED, MESSAGE_PAIR_FIRST, DISCOVERY_UNAVAILABLE,
    DISCOVERY_FAILED, ADDRESS_TIMED_OUT, ADDRESS_FAILED, ADDRESS_UNAVAILABLE,
    ADDRESS_UNAVAILABLE_CODE, ERROR_TEXT
}

internal data class Note(val kind: NoteKind, val detail: String? = null)

internal enum class VoiceField {
    Suppression,
    Level,
    HighPass,
    VoiceGate,
    AutoLeveling,
    EqLow,
    EqMid,
    EqHigh,
}

internal data class VoiceDraft(
    val suppression: Suppression,
    val levelDb: Int,
    val highPass: Boolean,
    val voiceGate: Boolean,
    val autoLeveling: Boolean,
    val eq: List<Int>,
)

internal fun Context.inEnglish(): Context =
    createConfigurationContext(
        android.content.res.Configuration(resources.configuration).apply { setLocale(java.util.Locale.ENGLISH) }
    )

internal fun diagnosticText(sections: List<DiagnosticSection>): String =
    sections.joinToString("\n") { section ->
        section.title + section.rows.joinToString("") { (label, value) -> "\n  $label: $value" }
    }

internal fun diagnostics(context: Context, ui: UiState, status: Snapshot): List<DiagnosticSection> {
    val stateLabel = if (status.connected) context.getString(R.string.status_connected) else context.getString(R.string.status_offline)
    return listOf(
        DiagnosticSection(
            context.getString(R.string.diagnostics_connection),
            listOf(context.getString(R.string.diagnostics_status) to stateLabel),
        )
    )
}

internal fun recordingModeDescription(context: Context, selected: Int, status: Snapshot): String = ""

internal fun voiceRuntimeDescription(status: Snapshot): UiText? = null
