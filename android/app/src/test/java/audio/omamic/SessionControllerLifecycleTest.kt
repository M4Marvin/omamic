package audio.omamic

import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class SessionControllerLifecycleTest {
    private val app = ApplicationProvider.getApplicationContext<OmamicApplication>()

    private fun drain() = shadowOf(Looper.getMainLooper()).idle()

    @Test
    fun swipe_away_then_notification_stop_keeps_the_process_scope_alive() {
        val controller = app.sessionController()
        // The Activity is gone while a pairing and an engine may be alive.
        controller.onUiDetached()
        drain()
        assertTrue(controller.scopeActive)

        // The notification STOP path, with no engine and no service attached:
        // it must complete on the process scope and never cancel it.
        controller.stop()
        drain()
        controller.forceStopEngine()
        drain()
        assertTrue(controller.scopeActive)
        assertFalse(controller.serviceAttached)
    }

    @Test
    fun a_recreated_activity_shares_one_controller_and_one_state() {
        val controller = app.sessionController()
        val first = SessionViewModel(app)
        val second = SessionViewModel(app)
        assertSame(controller.view, first.view)
        assertSame(controller.view, second.view)
        // Clearing one screen only detaches it; the shared state survives.
        controller.onUiDetached()
        drain()
        assertSame(controller.view, second.view)
    }
}