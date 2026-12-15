package audio.omamic

import android.Manifest
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.test.core.app.ApplicationProvider
import java.io.File
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class SessionControllerLifecycleTest {
    private val app = ApplicationProvider.getApplicationContext<OmamicApplication>()
    private val key = SecretKeySpec(ByteArray(32) { 11 }, "AES")
    private val controllers = mutableListOf<SessionController>()

    @After
    fun tearDown() {
        controllers.forEach { it.closeForTest() }
        controllers.clear()
        app.testController = null
        PermissionGate.launcher = null
    }

    private fun controller(engine: FakePhoneEngine): SessionController {
        File(app.noBackupFilesDir, "identity.gcm").delete()
        val controller =
            SessionController(
                app,
                dispatcher = Dispatchers.Unconfined,
                engineDispatcher = Dispatchers.IO,
                identityStore = IdentityStore(app, keyProvider = { key }),
                engineFactory = { _, _ -> engine },
            )
        controllers += controller
        await("controller bootstrap") {
            controller.bootstrapComplete && controller.view.value.ready
        }
        return controller
    }

    private fun await(what: String, cond: () -> Boolean) {
        runBlocking {
            withTimeout(5_000) {
                while (!cond()) {
                    shadowOf(Looper.getMainLooper()).idle()
                    yield()
                }
            }
        }
        shadowOf(Looper.getMainLooper()).idle()
        if (!cond()) throw AssertionError("timed out waiting for $what")
    }

    private fun attachService(
        controller: SessionController
    ): Pair<SessionService, org.robolectric.android.controller.ServiceController<SessionService>> {
        val serviceController = Robolectric.buildService(SessionService::class.java)
        val service = serviceController.get()
        service.attachControllerForTest(controller)
        serviceController.create()
        assertTrue("service must attach to the injected controller", controller.serviceAttached)
        return service to serviceController
    }

    private fun startActive(controller: SessionController, service: SessionService) {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(Settings(mic = true))
        val started = requireNotNull(shadowOf(app).nextStartedService) { "START intent not queued" }
        service.onStartCommand(started, 0, 1)
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test
    fun swipe_away_then_notification_stop_keeps_the_process_scope_alive() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            startActive(controller, service)
            assertEquals(1, engine.starts.size)
            assertTrue(service.foregroundActive)

            controller.onUiDetached()
            shadowOf(Looper.getMainLooper()).idle()
            assertTrue(controller.scopeActive)

            service.onStartCommand(
                android.content
                    .Intent(app, SessionService::class.java)
                    .setAction(SessionService.STOP),
                0,
                2,
            )
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals(1, engine.stopped)
            assertFalse(controller.view.value.settings.mic)
            assertFalse(service.foregroundActive)
            assertTrue(controller.scopeActive)

            controller.connect()
            assertEquals(1, engine.connected)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun a_recreated_activity_shares_one_controller_and_one_state() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        app.testController = controller
        val (service, serviceController) = attachService(controller)
        try {
            val firstOwner =
                object : ViewModelStoreOwner {
                    override val viewModelStore = ViewModelStore()
                }
            val first =
                ViewModelProvider(
                    firstOwner,
                    ViewModelProvider.AndroidViewModelFactory.getInstance(app),
                )[SessionViewModel::class.java]
            assertSame(controller.view, first.view)

            startActive(controller, service)
            assertEquals(1, engine.starts.size)
            val settingsBefore = controller.view.value.settings

            // Clearing the first screen store triggers SessionViewModel.onCleared().
            firstOwner.viewModelStore.clear()
            shadowOf(Looper.getMainLooper()).idle()
            assertTrue(controller.scopeActive)

            val secondOwner =
                object : ViewModelStoreOwner {
                    override val viewModelStore = ViewModelStore()
                }
            val second =
                ViewModelProvider(
                    secondOwner,
                    ViewModelProvider.AndroidViewModelFactory.getInstance(app),
                )[SessionViewModel::class.java]
            assertSame(controller.view, second.view)
            assertEquals(settingsBefore, controller.view.value.settings)
            assertEquals(1, engine.starts.size)
            assertEquals("recreation must never shut down the engine", 0, engine.shutdowns)
            secondOwner.viewModelStore.clear()
        } finally {
            serviceController.destroy()
        }
    }
}
