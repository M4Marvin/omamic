package audio.omamic.ui.console

import audio.omamic.SessionState
import audio.omamic.UiState
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.Suppression
import audio.omamic.ui.eqIsFlat

internal enum class MicChannelState {
    OFF,
    CONNECTING,
    LIVE,
    MUTED,
}

internal enum class PcAudioChannelState {
    OFF,
    CONNECTING,
    LISTENING,
}

internal enum class HostTransport {
    WIFI,
    USB,
}

internal enum class DspPatchModule {
    DENOISE,
    LOW_CUT,
    EQ,
    GATE,
    AUTO_LEVEL,
}

internal enum class OfflineTelemetryStatus {
    LINKING,
    OFFLINE,
}

internal sealed interface ConsoleStatusLine {
    data object Linking : ConsoleStatusLine

    data object Offline : ConsoleStatusLine

    data object Connected : ConsoleStatusLine

    data class Streaming(val rttMs: Double?, val drops: ULong, val usb: Boolean) : ConsoleStatusLine
}

internal fun offlineTelemetryStatus(ui: UiState): OfflineTelemetryStatus =
    if (ui.pending || ui.state == SessionState.RECONNECTING) {
        OfflineTelemetryStatus.LINKING
    } else {
        OfflineTelemetryStatus.OFFLINE
    }

internal fun isOfflineLinkFailure(failure: Failure): Boolean =
    when (failure) {
        is Failure.ConnectTimeout,
        is Failure.ControlTimeout,
        is Failure.DesktopUnavailable,
        is Failure.Moved,
        is Failure.ComputerRefused,
        is Failure.UnexpectedReply -> true
        else -> false
    }

internal fun routeFallback(ui: UiState): Failure? =
    ui.microphoneError ?: ui.listeningError ?: (ui.error as? Failure.AudioUnavailable)

internal fun micState(ui: UiState): MicChannelState {
    if (ui.microphoneRunning) {
        return if (ui.settings.muted) MicChannelState.MUTED else MicChannelState.LIVE
    }
    if (ui.settings.mic && ui.error == null) {
        if (ui.settings.muted && ui.connected) return MicChannelState.MUTED
        if (
            ui.connected ||
                ui.pending ||
                ui.state == SessionState.RECONNECTING ||
                (ui.paired && !ui.revoked)
        ) {
            return MicChannelState.CONNECTING
        }
    }
    return MicChannelState.OFF
}

internal fun pcAudioState(ui: UiState): PcAudioChannelState {
    if (ui.listeningRunning) return PcAudioChannelState.LISTENING
    if (
        ui.settings.playback &&
            ui.error == null &&
            (ui.connected ||
                ui.pending ||
                ui.state == SessionState.RECONNECTING ||
                (ui.paired && !ui.revoked))
    ) {
        return PcAudioChannelState.CONNECTING
    }
    return PcAudioChannelState.OFF
}

internal fun isMicActive(ui: UiState): Boolean = micState(ui) != MicChannelState.OFF

internal fun isPcAudioActive(ui: UiState): Boolean = pcAudioState(ui) != PcAudioChannelState.OFF

internal fun isConsoleAudioEnabled(ui: UiState): Boolean = ui.connected && ui.paired && !ui.revoked

internal fun consoleStatusLine(ui: UiState): ConsoleStatusLine {
    if (!ui.connected) {
        return when (offlineTelemetryStatus(ui)) {
            OfflineTelemetryStatus.LINKING -> ConsoleStatusLine.Linking
            OfflineTelemetryStatus.OFFLINE -> ConsoleStatusLine.Offline
        }
    }
    if (!ui.microphoneRunning && !ui.listeningRunning) {
        return ConsoleStatusLine.Connected
    }
    val snapshot = ui.snapshot
    val drops = snapshot?.let { it.captureDrops + (it.transportDrops ?: 0uL) } ?: 0uL
    return ConsoleStatusLine.Streaming(
        rttMs = snapshot?.rttMs,
        drops = drops,
        usb = hostTransport(ui) == HostTransport.USB,
    )
}

internal fun hostTransport(ui: UiState): HostTransport? {
    if (!ui.connected) return null
    return when {
        ui.link == Link.WIFI -> HostTransport.WIFI
        ui.link == Link.USB || ui.link == Link.TETHERED || ui.selectedOnUsb -> HostTransport.USB
        else -> null
    }
}

internal fun activeDspModules(ui: UiState): List<DspPatchModule> {
    val draft = ui.voiceDraft ?: return emptyList()
    return buildList {
        if (draft.suppression != Suppression.NONE) add(DspPatchModule.DENOISE)
        if (draft.highPass) add(DspPatchModule.LOW_CUT)
        if (!eqIsFlat(draft)) add(DspPatchModule.EQ)
        if (draft.voiceGate) add(DspPatchModule.GATE)
        if (draft.autoLeveling) add(DspPatchModule.AUTO_LEVEL)
    }
}
