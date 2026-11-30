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

/**
 * The screens' read on the view: the derived flags the core already computed, plus the typed
 * failures as words. Nothing here decides anything.
 */
internal class Snapshot(private val view: UiView) {
    val status: Status? = view.status
    val state: SessionState = view.state
    val connected: Boolean = view.connected
    val endpoint: String? = view.endpoint
    val reconnectAllowed: Boolean = view.reconnectAllowed
    val revoked: Boolean = view.revoked
    val owner: String? = view.owner
    val generation: ULong = view.generation ?: 0uL
    val owned: Boolean = view.owned
    val inUse: Boolean = view.inUse
    val routes: DesktopRoutes? = view.status?.desktopRoutes
    val audio: AudioInfo? = view.status?.audio

    fun running(index: Int): Boolean =
        if (index == 0) view.microphoneRunning else view.listeningRunning

    fun error(index: Int): FailureSurface? =
        (if (index == 0) view.microphoneError else view.listeningError)?.let {
            failureSurface(it, index, view.desktop)
        }

    /** The engine's own words for an error, for the diagnostics report only. */
    fun errorDetail(index: Int): String? =
        (if (index == 0) view.microphoneError else view.listeningError)?.let { failureDetail(it) }
}

/**
 * The screens' state, shaped like the old screens-state type so the composables read naturally,
 * backed by the core's view.
 */
internal class UiState(val view: UiView) {
    val settings: Settings = view.settings
    val session = SessionStatus(this)
    val paired: Boolean = view.paired
    val desktop: String = view.desktop ?: ""
    val message: UiText? = view.message?.let { noteText(it) }
    val messageKind: NoteKind? = view.message?.kind
    val ready: Boolean = view.ready
    val nearby: List<Computer> = view.nearby
    val incompatible: List<Computer> = view.incompatible
    val saved: List<SavedComputer> = view.saved
    val selected: String? = view.selected
    val pairingName: String? = view.pairing?.name
    val pairingCode: String? = view.pairing?.code
    val pairingConfirm: Boolean = view.pairing?.confirm ?: false
    val trusted: Boolean = view.trusted
    val discovering: Boolean = view.discovering
    val quiet: Boolean = view.quiet

    /** The connected endpoint's link, or null while the tether is unknown. */
    val link: Link? =
        when (view.usb.subnets) {
            null -> null
            else -> view.link
        }

    /** Whether the selected computer answers on the tether right now. */
    val selectedOnUsb: Boolean = view.usb.endpoint?.fingerprint == view.selected

    companion object {
        fun empty() = UiState(UiViewInit())
    }
}

/** The session part of the state, as the composables read it. */
internal class SessionStatus(private val state: UiState) {
    private val view: UiView = state.view
    val settings: Settings = view.settings
    val status: Status? = view.status
    val pending: Boolean = view.pending
    val audioPending: Boolean = view.audioPending
    val error: FailureSurface? = view.error?.let { failureSurface(it, host = view.desktop) }
    val directionErrors: List<FailureSurface?> =
        listOf(
            view.microphoneError?.let { failureSurface(it, 0, view.desktop) },
            view.listeningError?.let { failureSurface(it, 1, view.desktop) },
        )
}

/** A fresh, all-defaults view for the screens before the core answers. */
internal fun UiViewInit(): UiView =
    UiView(
        version = 0uL,
        ready = false,
        settings = Settings(),
        status = null,
        state = SessionState.IDLE,
        connected = false,
        pending = false,
        audioPending = false,
        error = null,
        microphoneError = null,
        listeningError = null,
        microphoneRunning = false,
        listeningRunning = false,
        revoked = false,
        reconnectAllowed = true,
        inUse = false,
        owner = null,
        generation = null,
        owned = false,
        endpoint = null,
        paired = false,
        desktop = null,
        saved = emptyList(),
        selected = null,
        nearby = emptyList(),
        incompatible = emptyList(),
        pairing = null,
        trusted = true,
        discovering = false,
        quiet = false,
        usb = UsbView(subnets = null, endpoint = null),
        link = Link.NONE,
        voiceDraft = null,
        voicePending = emptyList(),
        message = null,
    )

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

/**
 * The boilerplate the desktop dumps into sink names, stripped before it reaches the screen.
 * A bracketed hardware id becomes the quiet second line instead of shouting in the title.
 */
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

internal fun diagnostics(context: Context, ui: UiState, status: Snapshot): List<DiagnosticSection> {
    fun text(id: Int, vararg args: Any) = context.getString(id, *args)
    fun number(value: Number?, digits: Int = 0): String =
        value
            ?.toDouble()
            ?.takeIf { it.isFinite() }
            ?.let { String.format(Locale.ROOT, "%." + digits + "f", it) } ?: "?"
    val on = text(R.string.diagnostics_on)
    val off = text(R.string.diagnostics_off)
    val statusLabel = text(R.string.diagnostics_status)
    val details = status.status
    fun stream(
        rate: Int,
        lowLatency: Int,
        exclusive: Int,
        buffer: Int,
        xruns: Int,
        @StringRes xrunLabel: Int,
    ): List<Pair<String, String>> {
        if (rate <= 0) return emptyList()
        return listOfNotNull(
            text(R.string.diagnostics_sample_rate) to text(R.string.unit_hertz, rate),
            text(R.string.diagnostics_latency_mode) to
                text(
                    if (lowLatency == 1) R.string.diagnostics_latency_low
                    else R.string.diagnostics_latency_normal
                ),
            text(R.string.diagnostics_sharing) to
                text(
                    if (exclusive == 1) R.string.diagnostics_sharing_exclusive
                    else R.string.diagnostics_sharing_shared
                ),
            text(R.string.diagnostics_buffer) to text(R.string.unit_frames, "$buffer"),
            (text(xrunLabel) to "$xruns").takeIf { xruns >= 0 },
        )
    }
    val audio = status.audio
    val input =
        audio
            ?.let {
                stream(
                    it.inputRate,
                    it.inputLowLatency,
                    it.inputExclusive,
                    it.inputBuffer,
                    it.inputXruns,
                    R.string.diagnostics_overruns,
                )
            }
            .orEmpty()
    val output =
        audio
            ?.let {
                stream(
                    it.outputRate,
                    it.outputLowLatency,
                    it.outputExclusive,
                    it.outputBuffer,
                    it.outputXruns,
                    R.string.diagnostics_underruns,
                )
            }
            .orEmpty()
    return buildList {
        add(
            DiagnosticSection(
                text(R.string.diagnostics_app),
                listOf(
                    text(R.string.diagnostics_version) to ("${BuildConfig.VERSION_NAME} (compose)"),
                    text(R.string.diagnostics_android) to
                        ("${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})"),
                    text(R.string.diagnostics_phone) to ("${Build.MANUFACTURER} ${Build.MODEL}"),
                ),
            )
        )
        add(
            DiagnosticSection(
                text(R.string.diagnostics_connection),
                listOfNotNull(
                    statusLabel to
                        text(
                            when {
                                status.inUse -> R.string.diagnostics_in_use
                                status.connected -> R.string.status_connected
                                status.state == SessionState.RECONNECTING ->
                                    R.string.diagnostics_reconnecting
                                else -> R.string.status_offline
                            }
                        ),
                    (text(R.string.diagnostics_round_trip) to
                            text(R.string.unit_milliseconds, number(details?.rttMs, 1)))
                        .takeIf { status.connected },
                ),
            )
        )
        if (!status.connected) return@buildList
        add(
            DiagnosticSection(
                text(R.string.microphone),
                if (!status.running(0)) listOf(statusLabel to off)
                else
                    listOfNotNull(
                        statusLabel to
                            if (ui.settings.muted) text(R.string.diagnostics_muted) else on,
                        text(R.string.recording_mode) to
                            recordingModeDescription(context, ui.settings.source, status),
                        status.routes?.voiceRuntime?.let {
                            text(R.string.diagnostics_voice_processing) to
                                text(voiceRuntimeName(it))
                        },
                        text(R.string.diagnostics_dropped_packets) to
                            number(details?.transportDrops?.toLong()),
                    ) + input,
            )
        )
        val listening = details?.listeningStats
        add(
            DiagnosticSection(
                text(R.string.listen),
                if (!status.running(1)) listOf(statusLabel to off)
                else
                    listOf(
                        statusLabel to on,
                        text(R.string.diagnostics_jitter_buffer) to
                            text(R.string.unit_milliseconds, number(listening?.bufferMs)),
                        text(R.string.diagnostics_late_packets) to
                            number(listening?.late?.toLong()),
                        text(R.string.diagnostics_concealed_packets) to
                            number(listening?.concealed?.toLong()),
                    ) +
                        output +
                        listOf(
                            text(R.string.diagnostics_callback) to
                                text(
                                    R.string.unit_frames,
                                    number(details?.callbackFrames?.toLong()),
                                )
                        ),
            )
        )
        val error = text(R.string.diagnostics_error)
        listOfNotNull(
                (text(R.string.microphone) to
                        (status.errorDetail(0) ?: error)).takeIf { status.error(0) != null },
                (text(R.string.listen) to
                        (status.errorDetail(1) ?: error)).takeIf { status.error(1) != null },
            )
            .takeIf { it.isNotEmpty() }
            ?.let { add(DiagnosticSection(text(R.string.diagnostics_errors), it)) }
    }
}

@StringRes
private fun voiceRuntimeName(runtime: VoiceRuntime): Int =
    when (runtime) {
        VoiceRuntime.OFF -> R.string.diagnostics_voice_off
        VoiceRuntime.ACTIVE -> R.string.diagnostics_voice_active
        VoiceRuntime.BYPASSED -> R.string.diagnostics_voice_bypassed
        VoiceRuntime.RECOVERING -> R.string.diagnostics_voice_recovering
    }

/**
 * The copied report goes to the maintainer, so it is always in English: the default resources,
 * which every app bundle split includes.
 */
internal fun Context.inEnglish(): Context =
    createConfigurationContext(
        Configuration(resources.configuration).apply { setLocale(Locale.ENGLISH) }
    )

internal fun diagnosticText(sections: List<DiagnosticSection>): String =
    sections.joinToString(SEP) { section ->
        section.title +
            section.rows.joinToString("") { (label, value) -> SEP + "  " + label + ": " + value }
    }

private const val SEP = "\n"

internal fun recordingModeDescription(context: Context, selected: Int, status: Snapshot): String {
    fun title(value: Int) =
        microphoneSources.firstOrNull { it.value == value }?.let { context.getString(it.title) }
            ?: context.getString(R.string.recording_mode_unknown, value)
    val active = status.audio?.source?.takeIf { status.running(0) && it != 0 }
    return if (active == null || active == selected) title(selected)
    else context.getString(R.string.recording_mode_using, title(selected), title(active))
}

internal fun voiceRuntimeDescription(status: Snapshot): UiText? {
    if (!status.running(0)) return null
    return when (status.routes?.voiceRuntime) {
        VoiceRuntime.BYPASSED -> UiText(R.string.voice_bypassed)
        VoiceRuntime.RECOVERING -> UiText(R.string.voice_recovering)
        else -> null
    }
}
