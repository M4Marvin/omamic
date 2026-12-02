package audio.omamic

import audio.omamic.native.Failure
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SnapshotTest {
    @Test
    fun connectedEndpointIsReadyForTheUsbCheck() {
        val endpoint = "192.168.42.2:47165"
        val snapshot = Snapshot(view(connectedEndpoint = endpoint))
        assertEquals(endpoint, snapshot.endpoint)
        assertEquals(true, UsbSubnet(0xc0a82a81.toInt(), 24).contains(snapshot.endpoint!!))
        assertNull(Snapshot(view()).endpoint)
        assertNull(Snapshot(UiStateInit()).endpoint)
    }

    @Test
    fun aDirectionErrorFromTheEngineWinsOverTheLocalOne() {
        val refused = Failure.ComputerRefused(audio.omamic.native.Code.ROUTE_CONFLICT)
        val snapshot = Snapshot(view(microphoneError = refused))
        // The direction's own error wins; the local banner fills the other gap.
        assertEquals(
            UiText(R.string.failure_no_virtual_microphone),
            snapshot.error(0)?.text,
        )
        assertNull(snapshot.error(1))
    }
}
