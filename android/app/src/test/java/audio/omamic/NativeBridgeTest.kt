package audio.omamic

import audio.omamic.native.Engine
import audio.omamic.native.Failure
import audio.omamic.native.Pairing
import audio.omamic.native.SessionState
import audio.omamic.native.Settings
import audio.omamic.native.defaultPort
import audio.omamic.native.isCaptureSource
import audio.omamic.native.manualEndpoint
import audio.omamic.native.mdnsHost
import audio.omamic.native.registryCreate
import audio.omamic.native.registryPhone
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Calls the real Rust library, built for this machine, through the generated bindings. */
class NativeBridgeTest {
    @Test
    fun theEngineAnswersWithTypedStatus() {
        val phone = registryPhone(registryCreate())
        assertTrue(phone.certificate.isNotEmpty() && phone.desktop.isEmpty())
        Engine(phone.copy(desktop = phone.certificate, endpoint = "127.0.0.1:9")).use { engine ->
            val status = engine.set(Settings(mic = true, reconnect = false)).status
            assertFalse(status.microphone.running)
            assertNotNull(status.error)
            val stopped = engine.stop().status
            assertFalse(stopped.desired.mic)
            assertEquals(SessionState.IDLE, stopped.state)
        }
    }

    @Test
    fun aStatusChangeReachesAWaitingReaderAndShutdownReleasesIt() {
        val phone = registryPhone(registryCreate())
        Engine(phone.copy(desktop = phone.certificate, endpoint = "127.0.0.1:9")).use { engine ->
            val first = engine.changes(0UL)
            engine.set(Settings(mic = true, reconnect = false))
            val next = engine.changes(first.version)
            assertTrue(next.version > first.version)
            assertNotNull(next.status.error)
            var released: Throwable? = null
            val waiting = thread {
                released = runCatching { engine.changes(ULong.MAX_VALUE) }.exceptionOrNull()
            }
            engine.shutdown()
            waiting.join(5_000)
            assertTrue(released is Failure.EngineClosed)
        }
    }

    @Test
    fun theAppReadsItsProtocolRulesFromTheEngine() {
        assertEquals("2", PROTOCOL_VERSION)
        assertEquals(47165, defaultPort().toInt())
        assertEquals("omamic-aaaaaaaaaaaaaaaa.local", mdnsHost("a".repeat(64)))
        assertEquals("192.168.1.10:47165", manualEndpoint("192.168.1.10"))
        assertEquals(null, manualEndpoint("224.0.0.251"))
        assertTrue(isCaptureSource(7) && !isCaptureSource(2))
    }

    @Test
    fun aRustFailureArrivesAsItsKotlinException() {
        assertThrows(Failure.Internal::class.java) {
            Pairing(registryPhone(registryCreate()), "0.0.0.0:47165", "", "Phone", false, null).close()
        }
    }
}
