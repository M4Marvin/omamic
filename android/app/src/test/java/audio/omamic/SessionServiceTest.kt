package audio.omamic

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioDeviceCallback
import android.media.AudioManager
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.AudioIntentView
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.SavedDesktopView
import java.io.File
import java.security.KeyStoreException
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class SessionServiceTest {
    private val app = ApplicationProvider.getApplicationContext<OmamicApplication>()
    private val key = SecretKeySpec(ByteArray(32) { 3 }, "AES")
    private val controllers = mutableListOf<SessionController>()

    @After
    fun tearDown() {
        controllers.forEach { it.closeForTest() }
        controllers.clear()
        PermissionGate.launcher = null
        app.testController = null
    }

    private fun controller(
        engine: FakePhoneEngine,
        keyProvider: () -> javax.crypto.SecretKey = { key },
        awaitReady: Boolean = true,
        seedIdentity: Boolean = false,
    ): SessionController {
        File(app.noBackupFilesDir, "identity.gcm").delete()
        if (seedIdentity) IdentityStore(app, keyProvider = { key }).writeRaw(byteArrayOf(1, 2, 3))
        val controller =
            SessionController(
                app,
                dispatcher = Dispatchers.Main.immediate,
                engineDispatcher = Dispatchers.IO,
                identityStore = IdentityStore(app, keyProvider = keyProvider),
                engineFactory = { _, _ -> engine },
            )
        controllers += controller
        if (awaitReady) {
            await("controller bootstrap") {
                controller.bootstrapComplete && controller.view.value.ready
            }
        } else {
            await("controller bootstrap") { controller.bootstrapComplete }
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

    private fun startIntent(controller: SessionController, settings: Settings): Intent {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(settings)
        shadowOf(Looper.getMainLooper()).idle()
        return requireNotNull(shadowOf(app).nextStartedService) { "START intent not queued" }
    }

    private fun start(service: SessionService, controller: SessionController, settings: Settings) {
        val intent = startIntent(controller, settings)
        service.onStartCommand(intent, 0, 1)
        shadowOf(Looper.getMainLooper()).idle()
    }

    private fun stop(service: SessionService) {
        service.onStartCommand(
            Intent(app, SessionService::class.java).setAction(SessionService.STOP),
            0,
            2,
        )
    }

    private fun withoutSettings(intent: Intent): Intent =
        Intent(intent).apply { removeExtra("settings") }

    private fun withSettings(intent: Intent, settings: Settings?): Intent =
        Intent(intent).apply {
            removeExtra("settings")
            if (settings != null) putExtra("settings", settings.toBundle())
        }

    private fun saved(fingerprint: String, name: String, endpoint: String) =
        SavedDesktopView(fingerprint = fingerprint, name = name, endpoint = endpoint)

    private fun activeSnapshot(
        fingerprint: String,
        version: ULong,
    ): audio.omamic.native.PhoneStateSnapshot =
        emptySnapshot(version)
            .copy(
                selected = fingerprint,
                saved = listOf(saved(fingerprint, "Studio", "192.0.2.3:47165")),
                connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint),
                intent = AudioIntentView.Duplex(false),
                mic = DirectionView.RUNNING,
                playback = DirectionView.RUNNING,
            )

    private fun audioDeviceCallbacks(service: SessionService): Set<*> {
        val audioManager = service.getSystemService(AudioManager::class.java)
        val shadow = shadowOf(audioManager)
        var cls: Class<*>? = shadow.javaClass
        while (cls != null) {
            try {
                val field = cls.getDeclaredField("audioDeviceCallbacks")
                field.isAccessible = true
                return field.get(shadow) as Set<*>
            } catch (_: NoSuchFieldException) {
                cls = cls.superclass
            }
        }
        error("audioDeviceCallbacks field not found")
    }

    @Test
    fun stopCommandCallsControllerStopAndTearsDownForegroundSynchronously() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertTrue(service.foregroundActive)
            assertTrue(service.locksHeld())
            val notifications = app.getSystemService(NotificationManager::class.java)
            assertEquals(1, shadowOf(notifications).size())

            stop(service)
            shadowOf(Looper.getMainLooper()).idle()

            assertEquals(1, engine.stopped)
            assertFalse(service.locksHeld())
            assertFalse(service.foregroundActive)
            assertTrue(shadowOf(service).isStoppedBySelf)
            assertEquals(0, shadowOf(notifications).size())
            shadowOf(Looper.getMainLooper()).idle()
            assertTrue(
                "STOP must leave no delayed Runnables",
                shadowOf(Looper.getMainLooper()).isIdle,
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun failedSecondStartPromotionPreservesActiveEarlierForegroundSession() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true, playback = true))
            val committed = controller.view.value.settings
            assertEquals(1, engine.starts.size)

            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(
                Settings(mic = true, playback = false, source = VOICE_RECOGNITION_SOURCE)
            )
            val second = requireNotNull(shadowOf(app).nextStartedService)
            shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
            service.onStartCommand(second, 0, 1)
            shadowOf(Looper.getMainLooper()).idle()

            assertTrue(service.foregroundActive)
            assertTrue(service.locksHeld())
            assertFalse(shadowOf(service).isStoppedBySelf)
            assertEquals(1, engine.starts.size)
            assertEquals(committed, controller.view.value.settings)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun forgetWithAttachedServiceTearsDownForeground() {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        val fingerprint = "f".repeat(64)
        val engine = FakePhoneEngine(activeSnapshot(fingerprint, 1uL))
        val controller = controller(engine)
        await("active snapshot projected") { controller.view.value.microphoneRunning }
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertTrue(service.foregroundActive)
            val notifications = app.getSystemService(NotificationManager::class.java)
            assertEquals(1, shadowOf(notifications).size())

            controller.forget()
            shadowOf(Looper.getMainLooper()).idle()

            assertEquals(listOf(fingerprint), engine.forgotten)
            assertEquals(1, engine.stopped)
            assertFalse(service.locksHeld())
            assertFalse(service.foregroundActive)
            assertTrue(shadowOf(service).isStoppedBySelf)
            assertEquals(0, shadowOf(notifications).size())
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun onDestroyWhileForegroundStopsEngineAndReleasesLocksAndCallback() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertTrue(service.foregroundActive)
            assertTrue(service.locksHeld())
            assertEquals(1, audioDeviceCallbacks(service).size)

            serviceController.destroy()

            assertEquals(1, engine.stopped)
            assertFalse(service.locksHeld())
            assertFalse(service.foregroundActive)
            assertFalse(controller.serviceAttached)
            assertEquals(0, audioDeviceCallbacks(service).size)
        } finally {
            serviceController.destroy()
        }
    }

    private fun assertFreshInvalidStart(
        name: String,
        mutate: (controller: SessionController, intent: Intent) -> Intent,
    ) {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = true))
            val intent = requireNotNull(shadowOf(app).nextStartedService)
            val invalid = mutate(controller, intent)
            service.onStartCommand(invalid, 0, 1)
            shadowOf(Looper.getMainLooper()).idle()

            assertFalse("$name: must not stay foreground", service.foregroundActive)
            assertFalse("$name: must not hold locks", service.locksHeld())
            assertTrue("$name: fallback contract must stopSelf", shadowOf(service).isStoppedBySelf)
            assertTrue("$name: engine must not start", engine.starts.isEmpty())
            assertFalse("$name: UI settings must stay stopped", controller.view.value.settings.mic)
            assertFalse(
                "$name: UI settings must stay stopped",
                controller.view.value.settings.playback,
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun freshInvalidStartSatisfiesContractAndStopsSelf() {
        assertFreshInvalidStart("null bundle") { _, intent -> withoutSettings(intent) }
        assertFreshInvalidStart("both off") { _, intent ->
            withSettings(intent, Settings(mic = false, playback = false))
        }
        assertFreshInvalidStart("mic without permission") { _, intent ->
            shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
            intent
        }
    }

    @Test
    fun fallbackStartForegroundSecurityExceptionStillCallsStopSelf() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            shadowOf(service).setThrowInStartForeground(SecurityException("denied"))
            service.onStartCommand(
                Intent(app, SessionService::class.java).setAction(SessionService.START),
                0,
                1,
            )
            shadowOf(Looper.getMainLooper()).idle()
            assertFalse(service.foregroundActive)
            assertFalse(service.locksHeld())
            assertTrue(shadowOf(service).isStoppedBySelf)
            assertTrue(engine.starts.isEmpty())
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun promoteSecurityExceptionPreservesActiveSessionAndRevertsUiSettings() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            val activeSettings = controller.view.value.settings
            assertEquals(1, engine.starts.size)

            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = true, playback = true))
            val second = requireNotNull(shadowOf(app).nextStartedService)
            shadowOf(service).setThrowInStartForeground(SecurityException("denied"))
            service.onStartCommand(second, 0, 1)
            shadowOf(Looper.getMainLooper()).idle()

            assertTrue(service.foregroundActive)
            assertTrue(service.locksHeld())
            assertFalse(shadowOf(service).isStoppedBySelf)
            assertEquals(1, engine.starts.size)
            assertEquals(activeSettings, controller.view.value.settings)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun startWithNullEngineDoesNotHoldForegroundOrLocks() {
        val engine = FakePhoneEngine()
        val controller =
            controller(
                engine,
                keyProvider = { throw KeyStoreException("keystore locked") },
                awaitReady = false,
                seedIdentity = true,
            )
        await("identity unavailable") {
            controller.bootstrapComplete && controller.view.value.messageKind == NoteKind.ERROR_TEXT
        }
        val (service, serviceController) = attachService(controller)
        try {
            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = true))
            shadowOf(Looper.getMainLooper()).idle()
            assertNull("engine null must not start the service", shadowOf(app).nextStartedService)
            assertFalse(service.foregroundActive)
            assertFalse(service.locksHeld())
            service.onStartCommand(
                Intent(app, SessionService::class.java)
                    .setAction(SessionService.START)
                    .putExtra("settings", Settings(mic = true).toBundle())
                    .putExtra(SessionService.EXTRA_START_TOKEN, 1L),
                0,
                1,
            )
            shadowOf(Looper.getMainLooper()).idle()
            assertFalse(service.foregroundActive)
            assertFalse(service.locksHeld())
            assertTrue(engine.starts.isEmpty())
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun staleQueuedStartAfterStopIsRejectedAndDoesNotRestartMic() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertEquals(1, engine.starts.size)

            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = true, playback = true))
            val stale = requireNotNull(shadowOf(app).nextStartedService)

            controller.stop()
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals(1, engine.stopped)
            assertFalse(service.foregroundActive)
            assertFalse(controller.view.value.settings.mic)

            service.onStartCommand(stale, 0, 1)
            shadowOf(Looper.getMainLooper()).idle()
            assertEquals("stale START must not restart the engine", 1, engine.starts.size)
            assertFalse(controller.view.value.settings.mic)
            assertFalse(controller.view.value.settings.playback)
            assertFalse(service.foregroundActive)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun mutedNotificationShowsMutedBodyAndUnmuteAction() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            val notifications = app.getSystemService(NotificationManager::class.java)
            service.notify(
                ServiceState.STREAMING,
                microphoneRunning = false,
                micWanted = true,
                muted = true,
                listeningRunning = false,
                desktop = "Studio",
            )
            val notification = shadowOf(notifications).allNotifications.last()
            val title =
                notification.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString().orEmpty()
            val body =
                notification.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString().orEmpty()
            assertTrue(
                "muted title must say muted: $title",
                title.contains(app.getString(R.string.notification_muted)),
            )
            assertTrue(
                "muted body must show muted: $body",
                body.contains(app.getString(R.string.diagnostics_muted)),
            )
            val actionTitles = notification.actions.orEmpty().map { it.title.toString() }
            assertTrue(
                "muted notification must offer unmute: $actionTitles",
                actionTitles.contains(app.getString(R.string.notification_unmute)),
            )
            assertFalse(
                "muted notification must not offer mute: $actionTitles",
                actionTitles.contains(app.getString(R.string.notification_mute)),
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun audioDeviceCallbackGatedByForegroundAndUnregisteredOnDestroy() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            val callbacks = audioDeviceCallbacks(service)
            assertEquals(1, callbacks.size)
            val callback = callbacks.single() as AudioDeviceCallback
            callback.onAudioDevicesAdded(emptyArray())
            assertEquals(
                "background service must not forward device changes",
                0,
                engine.deviceChanges,
            )

            start(service, controller, Settings(mic = true))
            callback.onAudioDevicesAdded(emptyArray())
            assertEquals("foreground service forwards device changes", 1, engine.deviceChanges)

            serviceController.destroy()
            assertEquals(
                "onDestroy must unregister the audio callback",
                0,
                audioDeviceCallbacks(service).size,
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun foregroundServiceTypesMatchMicAndPlaybackPermissions() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true, playback = true))
            val types = service.foregroundServiceType
            assertTrue(types and ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE != 0)
            assertTrue(types and ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK != 0)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun micOnlyUsesMicrophoneForegroundType() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true, playback = false))
            assertEquals(
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE,
                service.foregroundServiceType,
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun pcAudioWithoutRecordAudioStartsMediaPlaybackOnly() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = false, playback = true))
            shadowOf(Looper.getMainLooper()).idle()
            val intent = requireNotNull(shadowOf(app).nextStartedService)
            service.onStartCommand(intent, 0, 1)
            shadowOf(Looper.getMainLooper()).idle()

            assertTrue(service.foregroundActive)
            assertTrue(service.locksHeld())
            assertEquals(
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
                service.foregroundServiceType,
            )
            assertEquals(1, engine.starts.size)
            assertFalse(engine.starts.single().mic)
            assertTrue(engine.starts.single().playback)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun rapidTelemetrySnapshotsDoNotRepostNotification() {
        val fingerprint = "a".repeat(64)
        val engine = FakePhoneEngine(activeSnapshot(fingerprint, 1uL))
        val controller = controller(engine)
        await("active snapshot projected") { controller.view.value.microphoneRunning }
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true, playback = true))
            val baseline = service.postedNotifications
            for (i in 1..64) {
                engine.snapshotValue =
                    activeSnapshot(fingerprint, (i + 1).toULong())
                        .copy(microphoneLevel = i / 64f, rttMs = i.toDouble())
                await("telemetry $i") { controller.view.value.version == (i + 1).toULong() }
            }
            assertEquals(
                "unchanged state from meter and RTT telemetry must post once",
                1,
                service.postedNotifications - baseline,
            )
            engine.snapshotValue =
                activeSnapshot(fingerprint, 66uL).copy(intent = AudioIntentView.Duplex(true))
            await("muted transition") { controller.view.value.version == 66uL }
            assertEquals(
                "a real state transition must post a new notification",
                2,
                service.postedNotifications - baseline,
            )
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    @Config(sdk = [29])
    fun foregroundServiceTypesOnApi29() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true, playback = true))
            val types = service.foregroundServiceType
            assertEquals(0, types and ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
            assertTrue(types and ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK != 0)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun coreStoppedAndRevokedSnapshotsTearDownForegroundAndClearLastSent() {
        val fingerprint = "e".repeat(64)
        val engine = FakePhoneEngine(activeSnapshot(fingerprint, 1uL))
        val controller = controller(engine)
        await("active snapshot projected") { controller.view.value.microphoneRunning }
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertTrue(service.foregroundActive)

            engine.snapshotValue =
                activeSnapshot(fingerprint, 2uL)
                    .copy(
                        intent = AudioIntentView.Stopped,
                        mic = DirectionView.STOPPED,
                        playback = DirectionView.STOPPED,
                    )
            await("core stopped tears down foreground") {
                controller.view.value.version == 2uL && !service.foregroundActive
            }
            assertFalse(controller.view.value.settings.mic)
            assertFalse(controller.view.value.settings.playback)
            assertFalse(service.locksHeld())
        } finally {
            serviceController.destroy()
        }

        val engine2 = FakePhoneEngine(activeSnapshot(fingerprint, 1uL))
        val controller2 = controller(engine2)
        await("active snapshot projected") { controller2.view.value.microphoneRunning }
        val (service2, serviceController2) = attachService(controller2)
        try {
            start(service2, controller2, Settings(mic = true))
            assertTrue(service2.foregroundActive)
            engine2.snapshotValue =
                activeSnapshot(fingerprint, 2uL)
                    .copy(
                        connection = ConnectionView.Revoked,
                        intent = AudioIntentView.Stopped,
                        mic = DirectionView.STOPPED,
                        playback = DirectionView.STOPPED,
                    )
            await("revoked snapshot tears down foreground") {
                controller2.view.value.version == 2uL && !service2.foregroundActive
            }
            assertFalse(controller2.view.value.settings.mic)
            assertFalse(controller2.view.value.settings.playback)
            assertFalse(service2.locksHeld())
            assertNotNull(service2)
        } finally {
            serviceController2.destroy()
        }
    }

    @Test
    fun inactiveSnapshotAfterStartDoesNotClearRequestedMicrophone() {
        val fingerprint = "f".repeat(64)
        val engine = FakePhoneEngine(emptySnapshot(1uL))
        val controller = controller(engine)
        val (service, serviceController) = attachService(controller)
        try {
            start(service, controller, Settings(mic = true))
            assertTrue(service.foregroundActive)
            assertTrue(controller.view.value.settings.mic)

            engine.snapshotValue = emptySnapshot(2uL)
            await("inactive snapshot after start") { controller.view.value.version == 2uL }
            assertTrue(controller.view.value.settings.mic)
            assertTrue(service.foregroundActive)

            engine.snapshotValue =
                activeSnapshot(fingerprint, 3uL)
                    .copy(intent = AudioIntentView.MicOnly(false), playback = DirectionView.STOPPED)
            await("active snapshot after start") {
                controller.view.value.version == 3uL && controller.view.value.microphoneRunning
            }
            assertTrue(controller.view.value.settings.mic)
        } finally {
            serviceController.destroy()
        }
    }
}
