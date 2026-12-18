package audio.omamic.ui.console

import audio.omamic.Settings
import audio.omamic.UiState
import audio.omamic.native.AudioIntentView
import audio.omamic.native.Code
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.PairingView
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.SavedDesktopView
import audio.omamic.native.Suppression
import audio.omamic.native.VoiceDraft
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConsoleStateTest {
    private fun snapshot(
        selected: String? = "fp",
        connection: ConnectionView = ConnectionView.Connected("192.168.1.10:47165", "fp"),
        mic: DirectionView = DirectionView.STOPPED,
        playback: DirectionView = DirectionView.STOPPED,
        pairing: PairingView = PairingView.Idle,
        saved: List<SavedDesktopView> =
            listOf(SavedDesktopView("fp", "beelink", "192.168.1.10:47165")),
        rttMs: Double? = null,
        transportDrops: ULong? = null,
        captureDrops: ULong = 0uL,
        error: Failure? = null,
    ): PhoneStateSnapshot =
        PhoneStateSnapshot(
            version = 1uL,
            selected = selected,
            connection = connection,
            intent = AudioIntentView.Stopped,
            mic = mic,
            playback = playback,
            pairing = pairing,
            saved = saved,
            error = error,
            desktopRoutes = null,
            ownershipOwner = null,
            ownershipGeneration = null,
            audio = null,
            listeningStats = null,
            callbackFrames = null,
            rttMs = rttMs,
            transportDrops = transportDrops,
            captureDrops = captureDrops,
            microphoneLevel = 0f,
        )

    private fun ui(
        snapshot: PhoneStateSnapshot,
        settings: Settings = Settings(),
        pairingComputer: String? = null,
        link: Link = Link.NONE,
        voiceDraft: VoiceDraft? = null,
    ): UiState =
        UiState(
            snapshot = snapshot,
            settings = settings,
            pairingComputer = pairingComputer,
            link = link,
            voiceDraft = voiceDraft,
        )

    @Test
    fun idleAndUnpairedHaveBothChannelsOff() {
        val idle = ui(snapshot())
        assertEquals(MicChannelState.OFF, micState(idle))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(idle))

        val unpaired =
            ui(
                snapshot(
                    selected = null,
                    connection = ConnectionView.NoDesktop,
                    saved = emptyList(),
                )
            )
        assertEquals(MicChannelState.OFF, micState(unpaired))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(unpaired))
        assertFalse(isMicActive(unpaired))
        assertFalse(isPcAudioActive(unpaired))
    }

    @Test
    fun microphoneOnlyProjectsConnectingLiveAndMuted() {
        val starting = ui(snapshot(mic = DirectionView.STARTING), Settings(mic = true))
        assertEquals(MicChannelState.CONNECTING, micState(starting))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(starting))
        assertTrue(isMicActive(starting))

        val running = ui(snapshot(mic = DirectionView.RUNNING), Settings(mic = true))
        assertEquals(MicChannelState.LIVE, micState(running))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(running))

        val mutedRunning =
            ui(snapshot(mic = DirectionView.RUNNING), Settings(mic = true, muted = true))
        assertEquals(MicChannelState.MUTED, micState(mutedRunning))

        val mutedClosed =
            ui(snapshot(mic = DirectionView.STOPPED), Settings(mic = true, muted = true))
        assertEquals(MicChannelState.MUTED, micState(mutedClosed))
        assertTrue(isMicActive(mutedClosed))

        val restarting =
            ui(snapshot(mic = DirectionView.STOPPED), Settings(mic = true, muted = false))
        assertEquals(MicChannelState.CONNECTING, micState(restarting))
    }

    @Test
    fun pcAudioOnlyProjectsConnectingAndListening() {
        val starting = ui(snapshot(playback = DirectionView.STARTING), Settings(playback = true))
        assertEquals(PcAudioChannelState.CONNECTING, pcAudioState(starting))
        assertEquals(MicChannelState.OFF, micState(starting))
        assertTrue(isPcAudioActive(starting))

        val listening = ui(snapshot(playback = DirectionView.RUNNING), Settings(playback = true))
        assertEquals(PcAudioChannelState.LISTENING, pcAudioState(listening))
        assertEquals(MicChannelState.OFF, micState(listening))
        assertTrue(isPcAudioActive(listening))
    }

    @Test
    fun liveMicrophoneAndListeningPcAudioRunTogether() {
        val both =
            ui(
                snapshot(mic = DirectionView.RUNNING, playback = DirectionView.RUNNING),
                Settings(mic = true, playback = true),
            )
        assertEquals(MicChannelState.LIVE, micState(both))
        assertEquals(PcAudioChannelState.LISTENING, pcAudioState(both))
        assertTrue(isMicActive(both))
        assertTrue(isPcAudioActive(both))
    }

    @Test
    fun mutedMicrophoneDoesNotInterruptListeningPcAudio() {
        val runningMic =
            ui(
                snapshot(mic = DirectionView.RUNNING, playback = DirectionView.RUNNING),
                Settings(mic = true, playback = true, muted = true),
            )
        assertEquals(MicChannelState.MUTED, micState(runningMic))
        assertEquals(PcAudioChannelState.LISTENING, pcAudioState(runningMic))
        assertTrue(isMicActive(runningMic))
        assertTrue(isPcAudioActive(runningMic))

        val closedMic =
            ui(
                snapshot(mic = DirectionView.STOPPED, playback = DirectionView.RUNNING),
                Settings(mic = true, playback = true, muted = true),
            )
        assertEquals(MicChannelState.MUTED, micState(closedMic))
        assertEquals(PcAudioChannelState.LISTENING, pcAudioState(closedMic))
    }

    @Test
    fun pcAudioOffWhileMicrophoneRunsLeavesMicrophoneLive() {
        val listening = ui(snapshot(mic = DirectionView.RUNNING), Settings(mic = true))
        assertEquals(MicChannelState.LIVE, micState(listening))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(listening))
        assertTrue(isMicActive(listening))
        assertFalse(isPcAudioActive(listening))
    }

    @Test
    fun screenOnFlagTracksEitherChannelIncludingConnectingAndMuted() {
        val idle = ui(snapshot())
        assertFalse(isMicActive(idle))
        assertFalse(isPcAudioActive(idle))

        val runningMic = ui(snapshot(mic = DirectionView.RUNNING), Settings(mic = true))
        assertTrue(isMicActive(runningMic))
        assertFalse(isPcAudioActive(runningMic))

        val runningPc = ui(snapshot(playback = DirectionView.RUNNING), Settings(playback = true))
        assertFalse(isMicActive(runningPc))
        assertTrue(isPcAudioActive(runningPc))

        val muted =
            ui(
                snapshot(mic = DirectionView.STOPPED, playback = DirectionView.RUNNING),
                Settings(mic = true, playback = true, muted = true),
            )
        assertTrue(isMicActive(muted))
        assertTrue(isPcAudioActive(muted))

        val starting = ui(snapshot(mic = DirectionView.STARTING), Settings(mic = true))
        assertTrue(isMicActive(starting))
    }

    @Test
    fun audioFailureDoesNotDemandTheFailedChannel() {
        val fault = snapshot(mic = DirectionView.ERROR, error = Failure.AudioFault("mic"))
        val state = ui(fault, Settings(mic = true))
        assertTrue(routeFallback(state) is Failure.AudioFault)
        assertEquals(MicChannelState.OFF, micState(state))
        assertFalse(isMicActive(state))
    }

    @Test
    fun hostTransportReportsWifiOrUsbOnlyWhileConnected() {
        val connected = snapshot()
        assertEquals(HostTransport.WIFI, hostTransport(ui(connected, link = Link.WIFI)))
        assertEquals(HostTransport.USB, hostTransport(ui(connected, link = Link.USB)))
        assertEquals(HostTransport.USB, hostTransport(ui(connected, link = Link.TETHERED)))
        assertNull(hostTransport(ui(connected, link = Link.NONE)))
        val disconnected = snapshot(connection = ConnectionView.Idle)
        assertNull(hostTransport(ui(disconnected, link = Link.WIFI)))
    }

    @Test
    fun pairedDisconnectedStartIntentProjectsConnectingUnlessRevoked() {
        val idle = snapshot(connection = ConnectionView.Idle)
        assertEquals(MicChannelState.CONNECTING, micState(ui(idle, Settings(mic = true))))
        assertEquals(
            PcAudioChannelState.CONNECTING,
            pcAudioState(ui(idle, Settings(playback = true))),
        )

        val revoked = snapshot(connection = ConnectionView.Revoked)
        assertEquals(MicChannelState.OFF, micState(ui(revoked, Settings(mic = true))))
        assertEquals(PcAudioChannelState.OFF, pcAudioState(ui(revoked, Settings(playback = true))))
    }

    @Test
    fun activeDspModulesReflectNonDefaultVoiceChainSettings() {
        val base = snapshot()
        assertEquals(emptyList<DspPatchModule>(), activeDspModules(ui(base)))

        val dry =
            VoiceDraft(
                suppression = Suppression.NONE,
                levelDb = 0.toByte(),
                highPass = false,
                voiceGate = false,
                autoLeveling = false,
                eq = listOf<Byte>(0, 0, 0),
            )
        assertEquals(emptyList<DspPatchModule>(), activeDspModules(ui(base, voiceDraft = dry)))

        val processed =
            dry.copy(
                suppression = Suppression.RNNOISE,
                highPass = true,
                eq = listOf<Byte>(2, 0, -1),
                voiceGate = true,
                autoLeveling = true,
            )
        assertEquals(
            listOf(
                DspPatchModule.DENOISE,
                DspPatchModule.LOW_CUT,
                DspPatchModule.EQ,
                DspPatchModule.GATE,
                DspPatchModule.AUTO_LEVEL,
            ),
            activeDspModules(ui(base, voiceDraft = processed)),
        )

        val dfnOnly = dry.copy(suppression = Suppression.DEEP_FILTER_NET)
        assertEquals(
            listOf(DspPatchModule.DENOISE),
            activeDspModules(ui(base, voiceDraft = dfnOnly)),
        )
    }

    @Test
    fun consoleAudioEnabledOnlyWhenConnectedPairedAndNotRevoked() {
        val connectedPaired = ui(snapshot())
        assertTrue(isConsoleAudioEnabled(connectedPaired))

        val pairedOffline = ui(snapshot(connection = ConnectionView.Idle))
        assertFalse(isConsoleAudioEnabled(pairedOffline))

        val pairedReconnecting = ui(snapshot(connection = ConnectionView.Reconnecting))
        assertFalse(isConsoleAudioEnabled(pairedReconnecting))

        val pairedConnecting = ui(snapshot(connection = ConnectionView.Connecting))
        assertFalse(isConsoleAudioEnabled(pairedConnecting))

        val pairedRevoked = ui(snapshot(connection = ConnectionView.Revoked))
        assertFalse(isConsoleAudioEnabled(pairedRevoked))

        val unpaired =
            ui(
                snapshot(
                    selected = null,
                    connection = ConnectionView.NoDesktop,
                    saved = emptyList(),
                )
            )
        assertFalse(isConsoleAudioEnabled(unpaired))
    }

    @Test
    fun offlineTelemetryStatusReflectsLinkingVsOffline() {
        val connecting = ui(snapshot(connection = ConnectionView.Connecting))
        assertEquals(OfflineTelemetryStatus.LINKING, offlineTelemetryStatus(connecting))

        val reconnecting = ui(snapshot(connection = ConnectionView.Reconnecting))
        assertEquals(OfflineTelemetryStatus.LINKING, offlineTelemetryStatus(reconnecting))

        val idle = ui(snapshot(connection = ConnectionView.Idle))
        assertEquals(OfflineTelemetryStatus.OFFLINE, offlineTelemetryStatus(idle))

        val unpaired =
            ui(
                snapshot(
                    selected = null,
                    connection = ConnectionView.NoDesktop,
                    saved = emptyList(),
                )
            )
        assertEquals(OfflineTelemetryStatus.OFFLINE, offlineTelemetryStatus(unpaired))
    }

    @Test
    fun consoleStatusLineReflectsOfflineConnectedAndStreamingStates() {
        val linking = ui(snapshot(connection = ConnectionView.Reconnecting))
        assertEquals(ConsoleStatusLine.Linking, consoleStatusLine(linking))

        val offline = ui(snapshot(connection = ConnectionView.Idle))
        assertEquals(ConsoleStatusLine.Offline, consoleStatusLine(offline))

        val connectedIdle =
            ui(snapshot(rttMs = 12.4, transportDrops = 0uL, captureDrops = 0uL), link = Link.WIFI)
        assertEquals(ConsoleStatusLine.Connected, consoleStatusLine(connectedIdle))

        val streamingWifi =
            ui(
                snapshot(
                    mic = DirectionView.RUNNING,
                    rttMs = 8.2,
                    transportDrops = 0uL,
                    captureDrops = 0uL,
                ),
                Settings(mic = true),
                link = Link.WIFI,
            )
        assertEquals(
            ConsoleStatusLine.Streaming(rttMs = 8.2, drops = 0uL, usb = false),
            consoleStatusLine(streamingWifi),
        )

        val streamingUsbNoRtt =
            ui(
                snapshot(playback = DirectionView.RUNNING, rttMs = null),
                Settings(playback = true),
                link = Link.USB,
            )
        assertEquals(
            ConsoleStatusLine.Streaming(rttMs = null, drops = 0uL, usb = true),
            consoleStatusLine(streamingUsbNoRtt),
        )

        val streamingWithDrops =
            ui(
                snapshot(
                    mic = DirectionView.RUNNING,
                    rttMs = 14.5,
                    transportDrops = 2uL,
                    captureDrops = 1uL,
                ),
                Settings(mic = true),
                link = Link.WIFI,
            )
        assertEquals(
            ConsoleStatusLine.Streaming(rttMs = 14.5, drops = 3uL, usb = false),
            consoleStatusLine(streamingWithDrops),
        )
    }

    @Test
    fun offlineLinkFailuresFoldOnlyConnectionErrors() {
        assertTrue(isOfflineLinkFailure(Failure.ConnectTimeout()))
        assertTrue(isOfflineLinkFailure(Failure.ControlTimeout()))
        assertTrue(isOfflineLinkFailure(Failure.DesktopUnavailable()))
        assertTrue(isOfflineLinkFailure(Failure.Moved()))
        assertTrue(isOfflineLinkFailure(Failure.ComputerRefused(Code.BUSY)))
        assertTrue(isOfflineLinkFailure(Failure.UnexpectedReply()))

        assertFalse(isOfflineLinkFailure(Failure.Revoked()))
        assertFalse(isOfflineLinkFailure(Failure.IdentityChanged()))
        assertFalse(isOfflineLinkFailure(Failure.ProtocolMismatch()))
        assertFalse(isOfflineLinkFailure(Failure.InUse(owner = null, generation = 1uL)))
        assertFalse(isOfflineLinkFailure(Failure.LocalStorageFailed()))
        assertFalse(isOfflineLinkFailure(Failure.AudioUnavailable()))
    }
}
