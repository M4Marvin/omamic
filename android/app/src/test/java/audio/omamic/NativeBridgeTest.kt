package audio.omamic

import audio.omamic.native.AudioSettings
import audio.omamic.native.Failure
import audio.omamic.native.PairTrust
import audio.omamic.native.PairingRequest
import audio.omamic.native.PhoneEngine
import audio.omamic.native.RegistryStorage
import audio.omamic.native.defaultPort
import audio.omamic.native.isCaptureSource
import audio.omamic.native.manualEndpoint
import audio.omamic.native.mdnsHost
import audio.omamic.native.parsePairingUri
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Calls the real Rust v3 library, built for this machine, through the generated bindings. */
class NativeBridgeTest {
    private class MemoryStorage : RegistryStorage {
        val saved = mutableListOf<ByteArray>()

        override fun save(blob: ByteArray) {
            synchronized(saved) { saved.add(blob) }
        }

        fun count(): Int = synchronized(saved) { saved.size }
    }

    @Test
    fun aFreshEnginePersistsItsIdentityAndAnswersWithSnapshots() {
        val storage = MemoryStorage()
        val before = storage.count()
        PhoneEngine(null, storage).use { engine ->
            assertEquals(before + 1, storage.count())
            val first = engine.snapshot()
            assertNotNull(first)
            engine.stop()
            val next = engine.nextSnapshot(first.version)
            assertTrue(next.version > first.version)
            assertTrue(storage.count() == 1)
            assertTrue(storage.saved.single().isNotEmpty())
        }
    }

    @Test
    fun aSnapshotChangeReachesAWaitingReaderAndShutdownReleasesIt() {
        val storage = MemoryStorage()
        PhoneEngine(null, storage).use { engine ->
            val first = engine.snapshot()
            val entered = CountDownLatch(1)
            val next = AtomicReference<audio.omamic.native.PhoneStateSnapshot?>(null)
            val waiting = thread {
                entered.countDown()
                next.set(runCatching { engine.nextSnapshot(first.version) }.getOrNull())
            }
            assertTrue(entered.await(5, TimeUnit.SECONDS))
            assertTrue("reader must be waiting before stop", waiting.isAlive)
            assertNull("nextSnapshot must not return before a change", next.get())
            engine.stop()
            waiting.join(5_000)
            assertFalse("nextSnapshot must return after stop", waiting.isAlive)
            val awakened = next.get()
            assertNotNull("nextSnapshot must wake after stop", awakened)
            assertTrue(awakened!!.version > first.version)

            val enteredShutdown = CountDownLatch(1)
            val released = AtomicReference<Throwable?>(null)
            val shutdownWaiter = thread {
                enteredShutdown.countDown()
                released.set(runCatching { engine.nextSnapshot(ULong.MAX_VALUE) }.exceptionOrNull())
            }
            assertTrue(enteredShutdown.await(5, TimeUnit.SECONDS))
            assertTrue("shutdown reader must be waiting", shutdownWaiter.isAlive)
            assertNull("nextSnapshot must not fail before shutdown", released.get())
            engine.shutdown()
            shutdownWaiter.join(5_000)
            assertFalse("nextSnapshot must return on shutdown", shutdownWaiter.isAlive)
            assertTrue(released.get() is Failure.EngineClosed)
        }
    }

    @Test
    fun realBindingsRoundTripTheCommandsTheShellUses() {
        val engine = PhoneEngine(null, MemoryStorage())
        try {
            engine.start(AudioSettings(mic = false, playback = false, muted = false))
            engine.stop()
            engine.setMuted(true)
            engine.setMuted(false)

            assertThrows(Failure.Internal::class.java) {
                engine.pair(
                    PairingRequest(
                        endpoint = "192.0.2.1:47165",
                        expectedFingerprint = "not-a-fingerprint",
                        desktopName = "Studio",
                        phoneName = "Pixel",
                        trust = PairTrust.RequireUserConfirm,
                    )
                )
            }
            engine.pair(
                PairingRequest(
                    endpoint = "192.0.2.1:47165",
                    expectedFingerprint = null,
                    desktopName = "Studio",
                    phoneName = "Pixel",
                    trust = PairTrust.RequireUserConfirm,
                )
            )
            engine.cancelPair()
            engine.selectDesktop("a".repeat(64))
            engine.forgetDesktop("a".repeat(64))
            engine.discoveryAdvert("a".repeat(64), "192.0.2.1:47165")
            assertTrue(engine.microphoneLevel() >= 0f)
        } finally {
            engine.shutdown()
        }
    }

    @Test
    fun theAppReadsItsProtocolRulesFromTheEngine() {
        assertEquals("3", PROTOCOL_VERSION)
        assertEquals(47165, defaultPort().toInt())
        assertEquals("omamic-aaaaaaaaaaaaaaaa.local", mdnsHost("a".repeat(64)))
        assertEquals("192.168.1.10:47165", manualEndpoint("192.168.1.10"))
        assertEquals(null, manualEndpoint("224.0.0.251"))
        assertTrue(isCaptureSource(7) && !isCaptureSource(2))
        val uri =
            "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=${"a".repeat(64)}&name=PC"
        assertNotNull(parsePairingUri(uri))
        assertEquals(null, parsePairingUri(uri.replace("v=3", "v=2")))
    }

    @Test
    fun aRustFailureArrivesAsItsKotlinException() {
        val engine = PhoneEngine(null, MemoryStorage())
        engine.shutdown()
        assertThrows(Failure.EngineClosed::class.java) { engine.nextSnapshot(0uL) }
    }
}
