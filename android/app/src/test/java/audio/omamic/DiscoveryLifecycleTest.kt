package audio.omamic

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DiscoveryLifecycleTest {
    @Test
    fun reconnect_discovery_runs_only_when_visible_or_reconnecting() {
        // With a computer selected:
        assertTrue(
            reconnectDiscoveryWanted(visible = true, selected = true, state = SessionState.IDLE)
        )
        assertTrue(
            reconnectDiscoveryWanted(
                visible = true,
                selected = true,
                state = SessionState.STREAMING,
            )
        )
        assertTrue(
            reconnectDiscoveryWanted(
                visible = false,
                selected = true,
                state = SessionState.RECONNECTING,
            )
        )
        assertFalse(
            reconnectDiscoveryWanted(visible = false, selected = true, state = SessionState.IDLE)
        )
        assertFalse(
            reconnectDiscoveryWanted(
                visible = false,
                selected = true,
                state = SessionState.STREAMING,
            )
        )
        assertFalse(
            reconnectDiscoveryWanted(
                visible = false,
                selected = true,
                state = SessionState.AUTHENTICATED,
            )
        )
        assertFalse(reconnectDiscoveryWanted(visible = false, selected = true, state = null))
        // Without a selected computer it never runs (no multicast lock held).
        assertFalse(
            reconnectDiscoveryWanted(
                visible = true,
                selected = false,
                state = SessionState.RECONNECTING,
            )
        )
        assertFalse(
            reconnectDiscoveryWanted(visible = false, selected = false, state = SessionState.IDLE)
        )
    }

    @Test
    fun screens_discovery_runs_only_visible_and_unselected() {
        assertTrue(screensDiscoveryWanted(visible = true, selected = false))
        assertFalse(screensDiscoveryWanted(visible = true, selected = true))
        assertFalse(screensDiscoveryWanted(visible = false, selected = false))
        assertFalse(screensDiscoveryWanted(visible = false, selected = true))
    }
}
