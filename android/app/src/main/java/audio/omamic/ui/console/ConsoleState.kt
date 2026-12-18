package audio.omamic.ui.console

import audio.omamic.SessionState
import audio.omamic.UiState
import audio.omamic.native.Failure
import audio.omamic.native.Link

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
    QUIC,
    USB,
}

internal fun routeFallback(ui: UiState): Failure? =
    ui.microphoneError ?: ui.listeningError ?: (ui.error as? Failure.AudioUnavailable)

internal fun micState(ui: UiState): MicChannelState {
    if (ui.microphoneRunning) {
        return if (ui.settings.muted) MicChannelState.MUTED else MicChannelState.LIVE
    }
    if (ui.settings.mic && ui.error == null) {
        if (ui.settings.muted && ui.connected) return MicChannelState.MUTED
        if (ui.connected || ui.pending || ui.state == SessionState.RECONNECTING) {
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
            (ui.connected || ui.pending || ui.state == SessionState.RECONNECTING)
    ) {
        return PcAudioChannelState.CONNECTING
    }
    return PcAudioChannelState.OFF
}

internal fun isMicActive(ui: UiState): Boolean = micState(ui) != MicChannelState.OFF

internal fun isPcAudioActive(ui: UiState): Boolean = pcAudioState(ui) != PcAudioChannelState.OFF

internal fun hostTransport(ui: UiState): HostTransport? {
    if (!ui.connected) return null
    return when {
        ui.link == Link.WIFI -> HostTransport.QUIC
        ui.link == Link.USB || ui.link == Link.TETHERED || ui.selectedOnUsb -> HostTransport.USB
        else -> null
    }
}
