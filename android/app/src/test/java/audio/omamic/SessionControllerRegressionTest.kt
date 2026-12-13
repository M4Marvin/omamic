package audio.omamic

import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.Direction
import audio.omamic.native.SessionState
import audio.omamic.native.Settings
import audio.omamic.native.Status
import audio.omamic.native.StatusUpdate
import audio.omamic.native.registryCreate
import audio.omamic.native.registryPhone
import audio.omamic.native.registryRemember
import audio.omamic.native.registrySaved
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class SessionControllerRegressionTest {
    private val app: OmamicApplication =
        ApplicationProvider.getApplicationContext<OmamicApplication>()

    private fun freshController(): SessionController {
        val controller = SessionController(app)
        await("bootstrap") { controller.view.value.ready && controller.storedIdentity != null }
        return controller
    }

    private fun await(what: String, timeoutMs: Long = 15_000, cond: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            shadowOf(Looper.getMainLooper()).idle()
            if (cond()) return
            Thread.sleep(25)
        }
        fail("timed out waiting for $what")
    }

    private fun status(mic: Boolean) =
        Status(
            state = SessionState.IDLE,
            reconnectAllowed = false,
            revoked = false,
            enrolled = false,
            desktop = "127.0.0.1:47165",
            connectedEndpoint = null,
            desired = Settings(mic = mic, playback = false, source = 0),
            microphone = Direction(running = false, error = null),
            listening = Direction(running = false, error = null),
            owner = null,
            ownershipGeneration = null,
            owned = false,
            desktopRoutes = null,
            error = null,
            audio = null,
            callbackFrames = null,
            rttMs = null,
            listeningStats = null,
            transportDrops = null,
        )

    @Test
    fun staleStatusVersionCannotResurrectStoppedMicrophone() {
        val controller = freshController()
        controller.applyStatus(StatusUpdate(6UL, status(mic = false)))
        assertFalse(controller.view.value.settings.mic)
        assertEquals(6UL, controller.lastAppliedVersion)

        // A late statusLoop tick carrying the pre-stop state must be dropped.
        controller.applyStatus(StatusUpdate(5UL, status(mic = true)))
        assertFalse(controller.view.value.settings.mic)
        assertFalse(controller.view.value.status!!.desired.mic)
        assertEquals(6UL, controller.lastAppliedVersion)
    }

    @Test
    fun applyGainsKeepsEchoCancellationInSpeakerDuplex() {
        val controller = freshController()
        try {
            controller.edit(Settings(mic = true, playback = true, source = 0))
            controller.applyGains()
            await("engine status after applyGains") { controller.view.value.status != null }
            // Routed like authorize(): Auto in speaker duplex becomes
            // VOICE_RECOGNITION (6) so the platform AEC stays engaged.
            assertEquals(
                VOICE_RECOGNITION_SOURCE,
                controller.view.value.status!!.desired.source,
            )
        } finally {
            runCatching { controller.engine?.shutdown() }
            runCatching { controller.engine?.close() }
        }
    }

    @Test
    fun switchingComputersReplacesTheEngineInsteadOfReusingThePin() {
        val controller = freshController()
        try {
            // Real generated certificates stand in for the two desktops: the
            // engine parses the pinned desktop certificate at construction.
            val certOne = registryPhone(registryCreate()).certificate
            val certTwo = registryPhone(registryCreate()).certificate
            var stored = controller.storedIdentity!!
            stored = registryRemember(stored, "One", certOne, "127.0.0.1:47165")
            stored = registryRemember(stored, "Two", certTwo, "127.0.0.1:47166")
            controller.storedIdentity = stored
            val saved = registrySaved(stored)
            val one = saved.first { it.name == "One" }
            val two = saved.first { it.name == "Two" }
            assertNotNull(one)
            assertNotNull(two)

            controller.select(one)
            await("first engine") {
                controller.engine != null && controller.engineFingerprint == one.fingerprint
            }
            val first = controller.engine!!

            controller.select(two)
            await("switched engine") {
                controller.engine != null &&
                    controller.engine !== first &&
                    controller.engineFingerprint == two.fingerprint
            }
            assertNotSame(first, controller.engine)
            assertEquals(two.fingerprint, controller.engineFingerprint)
            // shutdown() + close() freed the old UniFFI handle deterministically.
            assertTrue(first.uniffiIsDestroyed)
        } finally {
            runCatching { controller.engine?.shutdown() }
            runCatching { controller.engine?.close() }
        }
    }
}
