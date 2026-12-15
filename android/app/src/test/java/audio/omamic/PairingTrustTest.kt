package audio.omamic

import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.Failure
import audio.omamic.native.PairTrust
import audio.omamic.native.PairingRequest
import java.io.File
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Pairing trust at the Kotlin boundary: only the in-app camera scanner may use CameraQr, deep links
 * never forward their token, and trusted mode is wired through without leaking any token.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class PairingTrustTest {
    private val app = ApplicationProvider.getApplicationContext<OmamicApplication>()
    private val fingerprint = "a".repeat(64)
    private val token = "0123456789abcdef0123456789abcdef"
    private val key = SecretKeySpec(ByteArray(32) { 9 }, "AES")
    private val scheduler = TestCoroutineScheduler()
    private val dispatcher = StandardTestDispatcher(scheduler)
    private val controllers = mutableListOf<SessionController>()

    @After
    fun tearDown() {
        controllers.forEach { it.closeForTest() }
        controllers.clear()
        PermissionGate.launcher = null
    }

    private fun uri(token: String? = this.token, fp: String = fingerprint): String =
        "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$fp&name=PC" +
            (token?.let { "&t=$it" } ?: "")

    private fun controller(engine: FakePhoneEngine): SessionController {
        File(app.noBackupFilesDir, "identity.gcm").delete()
        val store = IdentityStore(app, keyProvider = { key })
        val controller =
            SessionController(
                app,
                dispatcher = dispatcher,
                engineDispatcher = Dispatchers.IO,
                identityStore = store,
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
                    scheduler.advanceUntilIdle()
                    yield()
                }
            }
        }
        scheduler.advanceUntilIdle()
        if (!cond()) throw AssertionError("timed out waiting for $what")
    }

    @Test
    fun deepLinkWithTokenNeverUsesCameraQrTrust() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.handlePairingUri(uri(), fromCamera = false)
        val request = engine.pairs.single()
        assertEquals(PairTrust.RequireUserConfirm, request.trust)
        assertEquals("192.168.1.42:47165", request.endpoint)
        assertEquals(fingerprint, request.expectedFingerprint)
        assertEquals("PC", request.desktopName)
        assertTrue(request.phoneName.isNotBlank())
    }

    @Test
    fun cameraQrWithValidTokenAndFingerprintUsesCameraQrTrust() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.handlePairingUri(uri(), fromCamera = true)
        val request = engine.pairs.single()
        assertEquals(PairTrust.CameraQr(token), request.trust)
        assertEquals("192.168.1.42:47165", request.endpoint)
        assertEquals(fingerprint, request.expectedFingerprint)
        assertEquals("PC", request.desktopName)
        assertTrue(request.phoneName.isNotBlank())
    }

    @Test
    fun malformedTokensAndFingerprintsAreRejected() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        val badTokens =
            listOf("", "abc", "0".repeat(31), "0".repeat(33), "A".repeat(32), "g".repeat(32))
        for (bad in badTokens) {
            assertNull("bad token $bad must not parse", PairingUriParser.parse(uri(token = bad)))
            assertNull(PairingUriParser.parse(uri(token = bad, fp = "a".repeat(64))))
            controller.handlePairingUri(uri(token = bad), fromCamera = true)
        }
        val badFingerprints =
            listOf("", "abc", "a".repeat(63), "a".repeat(65), "A".repeat(64), "g".repeat(64))
        for (bad in badFingerprints) {
            assertNull("bad fingerprint $bad must not parse", PairingUriParser.parse(uri(fp = bad)))
            controller.handlePairingUri(uri(fp = bad), fromCamera = false)
        }
        assertTrue("malformed URIs must never reach the engine", engine.pairs.isEmpty())
    }

    @Test
    fun fakeEngineValidatesPairingInputs() {
        val engine = FakePhoneEngine()
        assertThrows(Failure.Internal::class.java) {
            engine.pair(
                PairingRequest(
                    endpoint = "0.0.0.0:47165",
                    expectedFingerprint = fingerprint,
                    desktopName = "PC",
                    phoneName = "Phone",
                    trust = PairTrust.RequireUserConfirm,
                )
            )
        }
        assertThrows(Failure.Internal::class.java) {
            engine.pair(
                PairingRequest(
                    endpoint = "192.168.1.42:47165",
                    expectedFingerprint = "A".repeat(64),
                    desktopName = "PC",
                    phoneName = "Phone",
                    trust = PairTrust.RequireUserConfirm,
                )
            )
        }
        assertThrows(Failure.Internal::class.java) {
            engine.pair(
                PairingRequest(
                    endpoint = "192.168.1.42:47165",
                    expectedFingerprint = fingerprint,
                    desktopName = "PC",
                    phoneName = "Phone",
                    trust = PairTrust.CameraQr("short"),
                )
            )
        }
        assertThrows(Failure.Internal::class.java) {
            engine.pair(
                PairingRequest(
                    endpoint = "192.168.1.42:47165",
                    expectedFingerprint = null,
                    desktopName = "PC",
                    phoneName = "Phone",
                    trust = PairTrust.CameraQr(token),
                )
            )
        }
        assertThrows(Failure.Internal::class.java) {
            engine.pair(
                PairingRequest(
                    endpoint = "192.168.1.42:47165",
                    expectedFingerprint = fingerprint,
                    desktopName = "",
                    phoneName = "Phone",
                    trust = PairTrust.RequireUserConfirm,
                )
            )
        }
        assertTrue(engine.pairs.isEmpty())
    }

    @Test
    fun trustedModePreferencePersistsAndIsRestoredOnBootstrap() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.setTrusted(true)
        await("trusted mode write") { controller.persistenceIdle }
        assertTrue(runBlocking { withTimeout(5_000) { Preferences(app).trustedMode() } })
        controller.closeForTest()
        controllers.remove(controller)

        val restored = controller(FakePhoneEngine())
        assertTrue(restored.view.value.trusted)
        restored.setTrusted(false)
        await("trusted mode clear") { restored.persistenceIdle }
        assertFalse(runBlocking { withTimeout(5_000) { Preferences(app).trustedMode() } })
        restored.closeForTest()
        controllers.remove(restored)

        val cleared = controller(FakePhoneEngine())
        assertFalse(cleared.view.value.trusted)
    }

    @Test
    fun cameraTrustRequiresBothTokenAndFullFingerprint() {
        assertEquals(
            PairTrust.RequireUserConfirm,
            pairTrust(
                fromCamera = true,
                token = null,
                fingerprint = fingerprint,
                trustedMode = false,
            ),
        )
        assertEquals(
            PairTrust.RequireUserConfirm,
            pairTrust(fromCamera = true, token = token, fingerprint = "abc", trustedMode = false),
        )
        assertEquals(
            PairTrust.CameraQr(token),
            pairTrust(
                fromCamera = true,
                token = token,
                fingerprint = fingerprint,
                trustedMode = false,
            ),
        )
    }

    @Test
    fun trustedModePreferenceMapsToUserTrustedModeWithoutForwardingToken() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.setTrusted(true)
        assertTrue(controller.view.value.trusted)
        controller.handlePairingUri(uri(), fromCamera = false)
        assertEquals(PairTrust.UserTrustedMode, engine.pairs.single().trust)
        // Pairing from discovery/manual entry also follows the preference.
        controller.pair(
            Computer(
                name = "PC",
                fingerprint = fingerprint,
                endpoint = "192.168.1.42:47165",
                endpoints = listOf("192.168.1.42:47165"),
                version = "3",
            )
        )
        assertEquals(PairTrust.UserTrustedMode, engine.pairs.last().trust)
    }

    @Test
    fun manualIpPairingSendsSeparateDesktopAndPhoneNamesAndNeverAutoTrusts() {
        val engine = FakePhoneEngine()
        val controller = controller(engine)
        controller.setTrusted(true)
        assertTrue(controller.view.value.trusted)
        controller.pair(
            Computer(
                name = "Studio",
                fingerprint = "",
                endpoint = "192.168.1.42:47165",
                endpoints = listOf("192.168.1.42:47165"),
                version = "3",
            )
        )
        val request = engine.pairs.single()
        assertEquals(PairTrust.RequireUserConfirm, request.trust)
        assertNull(request.expectedFingerprint)
        assertEquals("Studio", request.desktopName)
        assertTrue(request.phoneName.isNotBlank())
        assertNotEquals(request.desktopName, request.phoneName)
    }
}
