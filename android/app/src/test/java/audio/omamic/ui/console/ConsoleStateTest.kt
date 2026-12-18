package audio.omamic.ui.console

import audio.omamic.Settings
import audio.omamic.UiState
import audio.omamic.native.AudioIntentView
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.PairingView
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.SavedDesktopView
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
            rttMs = null,
            transportDrops = null,
            captureDrops = 0uL,
            microphoneLevel = 0f,
        )

    private fun ui(
        snapshot: PhoneStateSnapshot,
        settings: Settings = Settings(),
        pairingComputer: String? = null,
        link: Link = Link.NONE,
    ): UiState =
        UiState(
            snapshot = snapshot,
            settings = settings,
            pairingComputer = pairingComputer,
            link = link,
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
    fun hostTransportReportsQuicOrUsbOnlyWhileConnected() {
        val wifi = snapshot()
        assertEquals(HostTransport.QUIC, hostTransport(ui(wifi, link = Link.WIFI)))
        assertEquals(HostTransport.USB, hostTransport(ui(wifi, link = Link.USB)))
        assertNull(hostTransport(ui(wifi, link = Link.NONE)))
        val disconnected = snapshot(connection = ConnectionView.Idle)
        assertNull(hostTransport(ui(disconnected, link = Link.WIFI)))
    }
}
