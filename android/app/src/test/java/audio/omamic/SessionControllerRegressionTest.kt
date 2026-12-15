package audio.omamic

import android.Manifest
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.AudioIntentView
import audio.omamic.native.ConnectionView
import audio.omamic.native.DirectionView
import audio.omamic.native.Link
import audio.omamic.native.PairTrust
import audio.omamic.native.PhoneEngineInterface
import audio.omamic.native.RegistryStorage
import audio.omamic.native.SavedDesktopView
import java.io.File
import java.security.KeyStoreException
import javax.crypto.SecretKey
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.withTimeout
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

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class SessionControllerRegressionTest {
    private val app = ApplicationProvider.getApplicationContext<OmamicApplication>()
    private val key = SecretKeySpec(ByteArray(32) { 5 }, "AES")
    private val scheduler = TestCoroutineScheduler()
    private val dispatcher = StandardTestDispatcher(scheduler)
    private val controllers = mutableListOf<SessionController>()

    @After
    fun tearDown() {
        controllers.forEach { it.closeForTest() }
        controllers.clear()
        PermissionGate.launcher = null
        app.testController = null
    }

    private fun controller(
        engine: FakePhoneEngine? = null,
        engineFactory: (ByteArray?, RegistryStorage) -> PhoneEngineInterface = { _, _ ->
            requireNotNull(engine)
        },
        keyProvider: () -> SecretKey = { key },
        awaitReady: Boolean = true,
        seedIdentity: Boolean = false,
    ): SessionController {
        File(app.noBackupFilesDir, "identity.gcm").delete()
        if (seedIdentity) IdentityStore(app, keyProvider = { key }).writeRaw(byteArrayOf(1, 2, 3))
        val store = IdentityStore(app, keyProvider = keyProvider)
        val controller =
            SessionController(
                app,
                dispatcher = dispatcher,
                engineDispatcher = Dispatchers.IO,
                identityStore = store,
                engineFactory = engineFactory,
            )
        controllers += controller
        if (awaitReady) {
            await("controller bootstrap") {
                controller.bootstrapComplete && controller.view.value.ready
            }
        }
        return controller
    }

    private fun await(what: String, cond: () -> Boolean) {
        try {
            runBlocking {
                withTimeout(5_000) {
                    while (!cond()) {
                        scheduler.advanceUntilIdle()
                        delay(1)
                    }
                }
            }
        } catch (e: Throwable) {
            throw AssertionError("timed out waiting for $what: ${e.message}", e)
        }
        scheduler.advanceUntilIdle()
        if (!cond()) throw AssertionError("timed out waiting for $what")
    }

    private fun saved(fingerprint: String, name: String, endpoint: String) =
        SavedDesktopView(fingerprint = fingerprint, name = name, endpoint = endpoint)

    private fun activeSnapshot(
        fingerprint: String,
        version: ULong,
        running: Boolean = true,
    ): audio.omamic.native.PhoneStateSnapshot =
        emptySnapshot(version)
            .copy(
                selected = fingerprint,
                saved = listOf(saved(fingerprint, "Studio", "192.0.2.3:47165")),
                connection = ConnectionView.Connected("192.0.2.3:47165", fingerprint),
                intent = if (running) AudioIntentView.Duplex(false) else AudioIntentView.Stopped,
                mic = if (running) DirectionView.RUNNING else DirectionView.STOPPED,
                playback = if (running) DirectionView.RUNNING else DirectionView.STOPPED,
            )

    private fun startSession(
        controller: SessionController,
        settings: Settings,
    ): android.content.Intent {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(settings)
        scheduler.advanceUntilIdle()
        val intent = requireNotNull(shadowOf(app).nextStartedService) { "START intent not queued" }
        val token = intent.getLongExtra(SessionService.EXTRA_START_TOKEN, -1L)
        val routed =
            settingsFrom(
                requireNotNull(intent.getBundleExtra("settings")) { "settings bundle missing" }
            )
        controller.onServiceStarted(token, routed)
        scheduler.advanceUntilIdle()
        return intent
    }

    private fun setStaleUsbAndLink(controller: SessionController) {
        val field = SessionController::class.java.getDeclaredField("_view")
        field.isAccessible = true
        @Suppress("UNCHECKED_CAST") val flow = field.get(controller) as MutableStateFlow<UiState>
        flow.value =
            flow.value.copy(
                usb =
                    UsbView(
                        subnets = emptyList(),
                        endpoint = UsbEndpoint("f".repeat(64), "192.0.2.9:47165"),
                    ),
                link = Link.WIFI,
            )
    }

    @Test
    fun switchingComputersSelectsOnTheSameEngineInsteadOfRecreatingIt() {
        val engines = mutableListOf<FakePhoneEngine>()
        var factoryCalls = 0
        val controller =
            controller(
                engineFactory = { _, _ ->
                    factoryCalls++
                    FakePhoneEngine().also { engines += it }
                }
            )
        assertEquals(1, factoryCalls)
        controller.select(saved("a".repeat(64), "One", "192.0.2.1:47165"))
        controller.select(saved("b".repeat(64), "Two", "192.0.2.2:47165"))
        scheduler.advanceUntilIdle()
        assertEquals(1, factoryCalls)
        assertEquals(listOf("a".repeat(64), "b".repeat(64)), engines.single().selected)
    }

    @Test
    fun applyGainsSendsOnlyTheGainWhenTheAudioPathIsUnchanged() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.edit(Settings(mic = true, playback = true, source = 0))
        startSession(controller, Settings(mic = true, playback = true, source = 0))
        assertEquals(VOICE_RECOGNITION_SOURCE, engine.starts.single().source)
        assertEquals(0, controller.view.value.settings.source)
        val starts = engine.starts.size

        controller.edit(controller.view.value.settings.copy(playbackGain = 1.5f))
        controller.applyGains()
        scheduler.advanceUntilIdle()
        assertEquals(starts, engine.starts.size)
        assertEquals(1.5f, engine.playGains.last())
    }

    @Test
    fun applyGainsPersistsRequestedAutoSourceNotRoutedFallback() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.edit(Settings(mic = true, playback = true, source = 0, playbackGain = 1.5f))
        await("setup edit persisted") { controller.persistenceIdle }
        startSession(
            controller,
            Settings(mic = true, playback = true, source = 0, playbackGain = 1.5f),
        )
        runBlocking { withTimeout(5_000) { Preferences(app).writeSettings(6, 0.25f) } }
        controller.applyGains()
        await("applyGains persisted") { controller.persistenceIdle }
        val saved = runBlocking { withTimeout(5_000) { Preferences(app).read() } }
        assertEquals(0, saved.source)
        assertEquals(1.5f, saved.playbackGain)
        assertEquals(VOICE_RECOGNITION_SOURCE, engine.starts.single().source)
        assertEquals(0, controller.view.value.settings.source)
    }

    @Test
    fun applyGainsWithBothDirectionsOffCallsStopNotStart() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.edit(Settings(mic = false, playback = false, playbackGain = 1.25f))
        controller.applyGains()
        scheduler.advanceUntilIdle()
        assertEquals(1, engine.stopped)
        assertTrue(engine.starts.isEmpty())
    }

    @Test
    fun refreshReadingsIgnoresStaleSnapshotVersion() {
        val engine = FakePhoneEngine(emptySnapshot(5uL))
        val controller = controller(engine)
        assertEquals(5uL, controller.view.value.version)
        val reads = engine.snapshotReads
        engine.snapshotValue =
            emptySnapshot(3uL)
                .copy(
                    selected = "d".repeat(64),
                    saved = listOf(saved("d".repeat(64), "Stale", "192.0.2.9:47165")),
                )
        controller.refreshReadings()
        await("stale snapshot read") { engine.snapshotReads > reads }
        assertEquals(5uL, controller.view.value.version)
        assertNull(controller.view.value.selected)
    }

    @Test
    fun staleSnapshotVersionFromDelayedCollectorNeverOverwritesNewerState() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val fresh = "a".repeat(64)
        engine.snapshotValue = activeSnapshot(fresh, 2uL)
        await("fresh snapshot projected") { controller.view.value.version == 2uL }
        engine.snapshotValue =
            emptySnapshot(1uL)
                .copy(
                    selected = "b".repeat(64),
                    saved = listOf(saved("b".repeat(64), "Stale", "192.0.2.9:47165")),
                )
        val reads = engine.snapshotReads
        controller.refreshReadings()
        await("stale snapshot read") { engine.snapshotReads > reads }
        assertEquals(2uL, controller.view.value.version)
        assertEquals(fresh, controller.view.value.selected)
    }

    @Test
    fun equalVersionRefreshReadingsUpdatesLiveTelemetryWithoutReconcilingService() {
        val fingerprint = "a".repeat(64)
        val engine = FakePhoneEngine(activeSnapshot(fingerprint, 1uL))
        val controller = controller(engine)
        await("active snapshot projected") { controller.view.value.microphoneRunning }
        val serviceController = Robolectric.buildService(SessionService::class.java)
        val service = serviceController.get()
        service.attachControllerForTest(controller)
        serviceController.create()
        try {
            shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
            controller.authorize(Settings(mic = true))
            scheduler.advanceUntilIdle()
            val started = requireNotNull(shadowOf(app).nextStartedService)
            service.onStartCommand(started, 0, 1)
            scheduler.advanceUntilIdle()
            assertTrue(service.foregroundActive)
            val reads = engine.snapshotReads
            engine.snapshotValue =
                activeSnapshot(fingerprint, 1uL, running = false)
                    .copy(
                        connection = ConnectionView.Revoked,
                        microphoneLevel = 0.75f,
                        rttMs = 12.0,
                    )
            controller.refreshReadings()
            await("live telemetry refreshed") {
                engine.snapshotReads > reads &&
                    controller.view.value.snapshot?.microphoneLevel == 0.75f
            }
            assertEquals(1uL, controller.view.value.version)
            assertTrue("telemetry refresh must not reconcile service", service.foregroundActive)
            assertTrue(controller.view.value.settings.mic)
        } finally {
            serviceController.destroy()
        }
    }

    @Test
    fun forgetForgetsTheSelectedDesktopAndStopsTheIntent() {
        val fingerprint = "c".repeat(64)
        val engine =
            FakePhoneEngine(
                emptySnapshot(1uL)
                    .copy(
                        selected = fingerprint,
                        saved = listOf(saved(fingerprint, "Studio", "192.0.2.3:47165")),
                    )
            )
        val controller = controller(engine)
        controller.forget()
        scheduler.advanceUntilIdle()
        assertEquals(listOf(fingerprint), engine.forgotten)
        assertFalse(controller.view.value.settings.mic)
        assertFalse(controller.view.value.settings.playback)
    }

    @Test
    fun forgetSelectedStopsActiveSessionAndReconcilesService() {
        val fingerprint = "e".repeat(64)
        val engine = FakePhoneEngine(activeSnapshot(fingerprint, version = 1uL))
        val controller = controller(engine)
        await("running projected") { controller.view.value.microphoneRunning }
        assertTrue(controller.view.value.listeningRunning)

        controller.forget()
        scheduler.advanceUntilIdle()

        assertEquals(listOf(fingerprint), engine.forgotten)
        assertEquals(1, engine.stopped)
        assertFalse(controller.view.value.settings.mic)
        assertFalse(controller.view.value.settings.playback)
        engine.snapshotValue =
            activeSnapshot(fingerprint, version = 2uL, running = false)
                .copy(selected = null, saved = emptyList(), connection = ConnectionView.Idle)
        controller.refreshReadings()
        await("snapshot after forget") { controller.view.value.version == 2uL }
        assertFalse(controller.view.value.microphoneRunning)
        assertFalse(controller.view.value.listeningRunning)
    }

    @Test
    fun stopSendsStopAndLeavesNoRequestedDirection() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.edit(Settings(mic = true, playback = true))
        controller.stop()
        scheduler.advanceUntilIdle()
        assertEquals(1, engine.stopped)
        assertFalse(controller.view.value.settings.mic)
        assertFalse(controller.view.value.settings.playback)
        assertTrue(controller.scopeActive)
    }

    @Test
    fun authorizeStartsImmediatelyWhenRecordAudioPermissionGranted() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        var launched: List<String>? = null
        PermissionGate.launcher = { needed -> launched = needed }
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(Settings(mic = true))
        scheduler.advanceUntilIdle()
        assertTrue(launched.orEmpty().contains(Manifest.permission.RECORD_AUDIO))
        assertTrue(engine.starts.isEmpty())

        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        PermissionGate.answered(
            mapOf(
                Manifest.permission.RECORD_AUDIO to true,
                Manifest.permission.POST_NOTIFICATIONS to false,
            )
        )
        scheduler.advanceUntilIdle()
        val started = requireNotNull(shadowOf(app).nextStartedService)
        assertEquals(SessionService.START, started.action)
        assertTrue(started.getBundleExtra("settings")?.getBoolean("mic") == true)
        assertFalse(
            "UI settings must not flip before service promotion succeeds",
            controller.view.value.settings.mic,
        )
        val token = started.getLongExtra(SessionService.EXTRA_START_TOKEN, -1L)
        controller.onServiceStarted(token, settingsFrom(started.getBundleExtra("settings")!!))
        scheduler.advanceUntilIdle()
        assertTrue(controller.view.value.settings.mic)
        assertEquals(1, engine.starts.size)
    }

    @Test
    fun authorizeRevertsCleanlyWhenRecordAudioPermissionDenied() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        var launched: List<String>? = null
        PermissionGate.launcher = { needed -> launched = needed }
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(Settings(mic = true))
        scheduler.advanceUntilIdle()
        assertTrue(launched.orEmpty().contains(Manifest.permission.RECORD_AUDIO))
        assertFalse(controller.view.value.settings.mic)

        PermissionGate.answered(
            mapOf(
                Manifest.permission.RECORD_AUDIO to false,
                Manifest.permission.POST_NOTIFICATIONS to false,
            )
        )
        scheduler.advanceUntilIdle()
        assertFalse(controller.view.value.settings.mic)
        assertEquals(NoteKind.PERMISSION_DENIED, controller.view.value.messageKind)
        assertTrue(engine.starts.isEmpty())
        assertNull(shadowOf(app).nextStartedService)
    }

    @Test
    fun engineFactoryFailureIsCaughtAndRetryableWithoutCrashingInit() {
        val engine = FakePhoneEngine()
        var calls = 0
        val controller =
            controller(
                engineFactory = { _, _ ->
                    calls++
                    if (calls == 1) throw IllegalStateException("engine construction failed")
                    engine
                },
                awaitReady = false,
            )
        await("factory failure surfaced") {
            controller.bootstrapComplete && controller.view.value.messageKind == NoteKind.ERROR_TEXT
        }
        assertEquals(1, calls)
        controller.retryIdentityLoad()
        await("retry attaches engine") { calls == 2 && controller.view.value.ready }
        await("retry clears error") { controller.view.value.messageKind == null }
    }

    @Test
    fun failedFreshStartRevertsUiSettingsToStopped() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.edit(Settings(mic = true, playback = false))
        scheduler.advanceUntilIdle()
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        controller.authorize(Settings(mic = true, playback = false))
        scheduler.advanceUntilIdle()
        val started = requireNotNull(shadowOf(app).nextStartedService)
        val token = started.getLongExtra(SessionService.EXTRA_START_TOKEN, -1L)
        controller.onServiceStartedFailed(token, keepExisting = false)
        scheduler.advanceUntilIdle()
        assertFalse(controller.view.value.settings.mic)
        assertFalse(controller.view.value.settings.playback)
        assertFalse(controller.view.value.settings.muted)
        assertTrue(engine.starts.isEmpty())
    }

    @Test
    fun coldLaunchPairingUriSurvivesUnavailableIdentityAndReplaysOnRetry() {
        val engine = FakePhoneEngine()
        var failing = true
        val controller =
            controller(
                engineFactory = { _, _ -> engine },
                keyProvider = { if (failing) throw KeyStoreException("keystore locked") else key },
                awaitReady = false,
                seedIdentity = true,
            )
        await("identity unavailable surfaced") {
            controller.bootstrapComplete && controller.view.value.messageKind == NoteKind.ERROR_TEXT
        }
        val fingerprint = "a".repeat(64)
        val token = "0123456789abcdef0123456789abcdef"
        val uri =
            "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$fingerprint&name=PC&t=$token"
        controller.handlePairingUri(uri, fromCamera = false)
        scheduler.advanceUntilIdle()
        assertTrue(engine.pairs.isEmpty())

        failing = false
        controller.retryIdentityLoad()
        await("queued pairing URI replayed") { engine.pairs.size == 1 }
        val request = engine.pairs.single()
        assertEquals("192.168.1.42:47165", request.endpoint)
        assertEquals(fingerprint, request.expectedFingerprint)
        assertEquals("PC", request.desktopName)
        assertEquals(PairTrust.RequireUserConfirm, request.trust)
        await("error cleared after retry") { controller.view.value.messageKind == null }
    }

    @Test
    fun engineClosedResetsEngineAndAllowsRetryIdentityLoad() {
        val first = FakePhoneEngine()
        val second = FakePhoneEngine()
        var calls = 0
        val controller =
            controller(
                engineFactory = { _, _ ->
                    calls++
                    if (calls == 1) first else second
                }
            )
        assertEquals(1, calls)
        first.shutdown()
        await("engine closed surfaced") {
            controller.view.value.messageKind == NoteKind.ERROR_TEXT &&
                !controller.view.value.settings.mic
        }
        controller.retryIdentityLoad()
        await("second engine attached") { calls == 2 && controller.view.value.ready }
        controller.connect()
        scheduler.advanceUntilIdle()
        assertEquals(1, second.connected)
    }

    @Test
    fun startDiscoveryStartsScanWhenPermissionAlreadyGrantedOrNewlyGranted() {
        val controller = controller(FakePhoneEngine())
        PermissionGate.launcher = null
        controller.visible(true)
        controller.startDiscovery()
        scheduler.advanceUntilIdle()
        assertTrue(controller.view.value.discovering)

        shadowOf(app).denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        var launched: List<String>? = null
        var granted: Boolean? = null
        PermissionGate.launcher = { needed -> launched = needed }
        PermissionGate.request(app, listOf(Manifest.permission.POST_NOTIFICATIONS)) { results ->
            granted = results[Manifest.permission.POST_NOTIFICATIONS]
        }
        assertEquals(listOf(Manifest.permission.POST_NOTIFICATIONS), launched)
        assertNull(granted)
        PermissionGate.answered(mapOf(Manifest.permission.POST_NOTIFICATIONS to true))
        assertTrue(granted == true)
    }

    @Test
    fun optionalNotificationDenialDoesNotBlockMicAuthorize() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        shadowOf(app).denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        var launched: List<String>? = null
        PermissionGate.launcher = { needed -> launched = needed }
        controller.authorize(Settings(mic = true))
        scheduler.advanceUntilIdle()
        assertEquals(listOf(Manifest.permission.POST_NOTIFICATIONS), launched)
        PermissionGate.answered(mapOf(Manifest.permission.POST_NOTIFICATIONS to false))
        scheduler.advanceUntilIdle()
        val started = requireNotNull(shadowOf(app).nextStartedService)
        assertEquals(SessionService.START, started.action)
        assertTrue(started.getBundleExtra("settings")?.getBoolean("mic") == true)
        assertNull(controller.view.value.message)
    }

    @Test
    fun selectAndForgetClearStaleUsbAndLinkState() {
        val fingerprint = "a".repeat(64)
        val engine =
            FakePhoneEngine(
                emptySnapshot(1uL)
                    .copy(
                        selected = fingerprint,
                        saved = listOf(saved(fingerprint, "Studio", "192.0.2.3:47165")),
                    )
            )
        val controller = controller(engine)
        await("selected projected") { controller.view.value.selected == fingerprint }

        setStaleUsbAndLink(controller)
        controller.select(saved(fingerprint, "Studio", "192.0.2.3:47165"))
        scheduler.advanceUntilIdle()
        assertEquals(UsbView(), controller.view.value.usb)
        assertEquals(Link.NONE, controller.view.value.link)

        setStaleUsbAndLink(controller)
        controller.forget()
        scheduler.advanceUntilIdle()
        assertEquals(UsbView(), controller.view.value.usb)
        assertEquals(Link.NONE, controller.view.value.link)
    }

    @Test
    fun continuousCollectorProjectsSnapshotsWithoutManualRefreshReadings() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val fingerprint = "a".repeat(64)
        engine.snapshotValue =
            emptySnapshot(2uL)
                .copy(
                    selected = fingerprint,
                    saved = listOf(saved(fingerprint, "Studio", "192.0.2.3:47165")),
                )
        await("collector projects snapshot") {
            controller.view.value.version == 2uL && controller.view.value.selected == fingerprint
        }
        assertNotNull(controller.view.value.snapshot)
    }
}
