package audio.omamic

import audio.omamic.native.AudioIntentView
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Failure
import audio.omamic.native.PairingView
import audio.omamic.native.PhoneStateSnapshot
import audio.omamic.native.SavedDesktopView
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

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

internal fun view(
    state: SessionState = SessionState.AUTHENTICATED,
    connectedEndpoint: String? = null,
    microphoneError: Failure? = null,
    microphoneRunning: Boolean = false,
): UiState {
    val connection =
        when (state) {
            SessionState.RECONNECTING -> ConnectionView.Reconnecting
            SessionState.IDLE -> ConnectionView.Idle
            else ->
                ConnectionView.Connected(
                    endpoint = connectedEndpoint ?: "",
                    fingerprint = "a".repeat(64),
                )
        }
    val snapshot =
        emptySnapshot()
            .copy(
                connection = connection,
                mic =
                    when {
                        microphoneError != null -> DirectionView.ERROR
                        microphoneRunning -> DirectionView.RUNNING
                        else -> DirectionView.STOPPED
                    },
                playback = DirectionView.STOPPED,
                error = microphoneError,
            )
    return UiState(ready = true, snapshot = snapshot)
}

class ViewTest {
    private val fingerprint = "a".repeat(64)
    private val saved = SavedDesktopView(fingerprint, "Studio", "192.0.2.3:47165")

    @Test
    fun stateAndConnectionFlagsFollowTheSnapshot() {
        assertEquals(SessionState.IDLE, emptySnapshot().let { UiState(snapshot = it).state })
        val connected =
            UiState(
                snapshot =
                    emptySnapshot()
                        .copy(connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint))
            )
        assertTrue(connected.connected)
        assertFalse(connected.pending)
        assertEquals(SessionState.AUTHENTICATED, connected.state)
        val streaming =
            connected.copy(snapshot = connected.snapshot!!.copy(mic = DirectionView.RUNNING))
        assertEquals(SessionState.STREAMING, streaming.state)
        val connecting =
            UiState(snapshot = emptySnapshot().copy(connection = ConnectionView.Connecting))
        assertTrue(connecting.pending)
        val reconnecting =
            UiState(snapshot = emptySnapshot().copy(connection = ConnectionView.Reconnecting))
        assertEquals(SessionState.RECONNECTING, reconnecting.state)
    }

    @Test
    fun audioPendingAndDirectionErrors() {
        val starting =
            UiState(
                snapshot =
                    emptySnapshot()
                        .copy(mic = DirectionView.STARTING, playback = DirectionView.STARTING)
            )
        assertTrue(starting.audioPending)
        val fault = Failure.AudioFault("mic")
        val micError =
            UiState(
                snapshot = emptySnapshot().copy(mic = DirectionView.ERROR, error = fault),
                ready = true,
            )
        assertEquals(fault, micError.microphoneError)
        assertNull(micError.listeningError)
        val playbackFault = Failure.AudioFault("playback")
        val playbackError =
            UiState(
                snapshot =
                    emptySnapshot().copy(playback = DirectionView.ERROR, error = playbackFault)
            )
        assertNull(playbackError.microphoneError)
        assertEquals(playbackFault, playbackError.listeningError)
        val refused = Failure.ComputerRefused(audio.omamic.native.Code.ROUTE_CONFLICT)
        val refusedState =
            UiState(
                snapshot =
                    emptySnapshot()
                        .copy(
                            mic = DirectionView.ERROR,
                            playback = DirectionView.ERROR,
                            error = refused,
                        )
            )
        assertEquals(refused, refusedState.microphoneError)
        assertEquals(refused, refusedState.listeningError)
    }

    @Test
    fun revokedInUseAndDesktopLabels() {
        val revoked = UiState(snapshot = emptySnapshot().copy(connection = ConnectionView.Revoked))
        assertTrue(revoked.revoked)
        val inUse =
            UiState(
                snapshot =
                    emptySnapshot()
                        .copy(
                            connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint),
                            ownershipOwner = "Other",
                            ownershipGeneration = 7uL,
                            selected = fingerprint,
                            saved = listOf(saved),
                        )
            )
        assertTrue(inUse.inUse)
        assertEquals("Studio", inUse.desktop)
        assertEquals("Studio", inUse.desktopString)
        assertEquals(7uL, inUse.generation)
        val endpointOnly =
            UiState(
                snapshot =
                    emptySnapshot()
                        .copy(connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint))
            )
        assertEquals("192.0.2.3:47165", endpointOnly.desktop)
        val usb = UiState(usb = UsbView(endpoint = UsbEndpoint(fingerprint, "192.0.2.9:47165")))
        val selectedUsb = usb.copy(snapshot = emptySnapshot().copy(selected = fingerprint))
        assertTrue(selectedUsb.selectedOnUsb)
    }

    @Test
    fun pairingViewsExposeNameCodeAndConfirm() {
        val confirming =
            UiState(
                pairingComputer = "Studio",
                snapshot = emptySnapshot().copy(pairing = PairingView.Confirming("123456")),
            )
        assertEquals("Studio", confirming.pairingName)
        assertEquals("123456", confirming.pairingCode)
        assertTrue(confirming.pairingConfirm)
        val approval =
            UiState(
                pairingComputer = "Studio",
                snapshot = emptySnapshot().copy(pairing = PairingView.AwaitingApproval("654321")),
            )
        assertEquals("Studio", approval.pairingName)
        assertEquals("654321", approval.pairingCode)
        assertFalse(approval.pairingConfirm)
        val idle =
            UiState(
                pairingComputer = "Studio",
                snapshot = emptySnapshot().copy(pairing = PairingView.Idle),
            )
        assertNull(idle.pairingName)
        assertNull(idle.pairingCode)
        assertFalse(idle.pairingConfirm)
    }

    @Test
    fun snapshotAndSessionStatusMirrorTheUiState() {
        val statusFailure = Failure.ConnectTimeout()
        val ui =
            UiState(
                ready = true,
                snapshot =
                    emptySnapshot()
                        .copy(
                            connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint),
                            selected = fingerprint,
                            saved = listOf(saved),
                            mic = DirectionView.RUNNING,
                            playback = DirectionView.RUNNING,
                            error = statusFailure,
                        ),
                settings = Settings(mic = true, playback = true, playbackGain = 0.5f),
            )
        val snapshot = Snapshot(ui)
        assertEquals(SessionState.STREAMING, snapshot.state)
        assertTrue(snapshot.connected)
        assertEquals("192.0.2.3:47165", snapshot.endpoint)
        assertTrue(snapshot.running(0))
        assertTrue(snapshot.running(1))
        assertNull(snapshot.error(0))
        val status = ui.session
        assertEquals(ui.settings, status.settings)
        assertEquals(ui.pending, status.pending)
        assertEquals(ui.audioPending, status.audioPending)
        assertEquals(R.string.failure_connect_timeout, status.error?.text?.id)
        assertEquals(
            ui.microphoneError?.let { R.string.failure_audio_device_disconnected } ?: -1,
            status.directionErrors[0]?.text?.id ?: -1,
        )
    }

    @Test
    fun computerVersionCompatibilityAndNewer() {
        val compatible =
            Computer("PC", fingerprint, "192.0.2.3:47165", listOf("192.0.2.3:47165"), "3")
        assertTrue(compatible.compatible())
        assertFalse(compatible.newer())
        val old = compatible.copy(version = "2")
        assertFalse(old.compatible())
        assertFalse(old.newer())
        val newer = compatible.copy(version = "4")
        assertFalse(newer.compatible())
        assertTrue(newer.newer())
        val junk = compatible.copy(version = "x")
        assertFalse(junk.compatible())
        assertFalse(junk.newer())
    }
}
