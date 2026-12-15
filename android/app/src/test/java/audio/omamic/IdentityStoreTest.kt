package audio.omamic

import android.content.Context
import android.util.AtomicFile
import androidx.test.core.app.ApplicationProvider
import audio.omamic.native.Failure
import audio.omamic.native.RegistryStorage
import java.io.File
import java.io.FileInputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.security.KeyStoreException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class IdentityStoreTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val key = SecretKeySpec(ByteArray(32) { 7 }, "AES")

    private fun store() = IdentityStore(context, keyProvider = { key })

    private fun file() = File(context.noBackupFilesDir, "identity.gcm")

    private class ThrowingAtomicFile(base: File, private val failure: () -> Exception) :
        AtomicFile(base) {
        override fun openRead(): FileInputStream = throw failure()
    }

    private fun await(what: String, cond: () -> Boolean) {
        runBlocking {
            withTimeout(5_000) {
                while (!cond()) {
                    delay(1)
                }
            }
        }
        if (!cond()) throw AssertionError("timed out waiting for $what")
    }

    private fun loaded(result: IdentityLoadResult): ByteArray {
        assertTrue("expected Loaded, got $result", result is IdentityLoadResult.Loaded)
        return (result as IdentityLoadResult.Loaded).bytes
    }

    @Test
    fun rawBytesRoundTripWithoutLeakingPlaintext() {
        file().delete()
        val plaintext = "omamic-secret-192.0.2.1".toByteArray()
        val identity = store()
        identity.writeRaw(plaintext)

        val ciphertext = file().readBytes()
        assertFalse(ciphertext.contentEquals(plaintext))
        assertFalse(String(ciphertext, Charsets.ISO_8859_1).contains("omamic-secret-192.0.2.1"))
        assertArrayEquals(plaintext, loaded(identity.read()))

        identity.asRegistryStorage().save(byteArrayOf(9, 8, 7))
        assertArrayEquals(byteArrayOf(9, 8, 7), loaded(identity.read()))
        assertFalse(String(file().readBytes(), Charsets.ISO_8859_1).contains("192.0.2"))
    }

    @Test
    fun concurrentWritesLeaveOneIntactBlob() {
        file().delete()
        val a = store()
        val b = store()
        val start = CountDownLatch(1)
        val pool = Executors.newFixedThreadPool(2)
        try {
            val one =
                pool.submit {
                    start.await()
                    a.writeRaw(byteArrayOf(1, 1, 1, 1))
                }
            val two =
                pool.submit {
                    start.await()
                    b.writeRaw(byteArrayOf(2, 2, 2, 2))
                }
            start.countDown()
            one.get(5, TimeUnit.SECONDS)
            two.get(5, TimeUnit.SECONDS)
            val stored = loaded(a.read())
            assertTrue(
                stored.contentEquals(byteArrayOf(1, 1, 1, 1)) ||
                    stored.contentEquals(byteArrayOf(2, 2, 2, 2))
            )
        } finally {
            pool.shutdownNow()
        }
    }

    @Test
    fun corruptIdentityIsDiscarded() {
        file().delete()
        file().writeBytes(ByteArray(32) { 0x5A })
        assertEquals(IdentityLoadResult.MissingOrCorrupt, store().read())
        assertFalse(file().exists())
    }

    @Test
    fun badLengthIsDiscarded() {
        file().delete()
        file().writeBytes(ByteArray(27) { 0x5A })
        assertEquals(IdentityLoadResult.MissingOrCorrupt, store().read())
        assertFalse(file().exists())
    }

    @Test
    fun oversizeBlobIsRejectedAndSaveMapsItToInternal() {
        file().delete()
        val oversize = ByteArray(MAX_STORED + 1) { 1 }
        assertThrows(IllegalArgumentException::class.java) { store().writeRaw(oversize) }
        assertThrows(Failure.Internal::class.java) { store().save(oversize) }
        assertEquals(IdentityLoadResult.MissingOrCorrupt, store().read())
    }

    @Test
    fun exactMaxStoredRoundTripsAsLoaded() {
        file().delete()
        val plaintext = ByteArray(MAX_STORED) { (it * 31 + 7).toByte() }
        val identity = store()
        identity.writeRaw(plaintext)
        assertEquals(MAX_STORED + 28, file().length().toInt())
        assertArrayEquals(plaintext, loaded(identity.read()))
    }

    @Test
    fun transientKeystoreFailureReturnsUnavailableAndKeepsFile() {
        file().delete()
        val blob = byteArrayOf(4, 5, 6, 7)
        store().writeRaw(blob)
        val bytesBefore = file().readBytes()
        val failing =
            IdentityStore(context, keyProvider = { throw KeyStoreException("keystore locked") })
        val result = failing.read()
        assertTrue("expected Unavailable, got $result", result is IdentityLoadResult.Unavailable)
        assertEquals("keystore locked", (result as IdentityLoadResult.Unavailable).cause.message)
        assertTrue(file().exists())
        assertArrayEquals(bytesBefore, file().readBytes())
        assertArrayEquals(blob, loaded(store().read()))
    }

    @Test
    fun transientIoFailureReturnsUnavailableAndKeepsFile() {
        file().delete()
        val blob = byteArrayOf(8, 7, 6, 5)
        store().writeRaw(blob)
        val bytesBefore = file().readBytes()
        val failing = IdentityStore(context, keyProvider = { throw IOException("storage busy") })
        val result = failing.read()
        assertTrue("expected Unavailable, got $result", result is IdentityLoadResult.Unavailable)
        assertEquals("storage busy", (result as IdentityLoadResult.Unavailable).cause.message)
        assertTrue(file().exists())
        assertArrayEquals(bytesBefore, file().readBytes())
        assertArrayEquals(blob, loaded(store().read()))
    }

    @Test
    fun readIoExceptionReturnsUnavailableAndPreservesFile() {
        file().delete()
        val blob = byteArrayOf(1, 2, 3, 4)
        store().writeRaw(blob)
        val before = file().readBytes()
        val failing =
            IdentityStore(
                context,
                keyProvider = { key },
                file = ThrowingAtomicFile(file()) { IOException("storage busy") },
            )
        val result = failing.read()
        assertTrue("expected Unavailable, got $result", result is IdentityLoadResult.Unavailable)
        assertTrue(file().exists())
        assertArrayEquals(before, file().readBytes())
        assertArrayEquals(blob, loaded(store().read()))
    }

    @Test
    fun existingFileNotFoundOnOpenReadReturnsUnavailableNotMissingOrCorrupt() {
        file().delete()
        val blob = byteArrayOf(5, 6, 7, 8)
        store().writeRaw(blob)
        val before = file().readBytes()
        assertTrue(file().exists())
        val failing =
            IdentityStore(
                context,
                keyProvider = { key },
                file = ThrowingAtomicFile(file()) { FileNotFoundException("permission denied") },
            )
        val result = failing.read()
        assertTrue("expected Unavailable, got $result", result is IdentityLoadResult.Unavailable)
        assertTrue("existing identity file must not be deleted", file().exists())
        assertArrayEquals(before, file().readBytes())
        assertArrayEquals(blob, loaded(store().read()))
    }

    @Test
    fun backupFileRestoresOriginalIdentity() {
        file().delete()
        File(file().path + ".bak").delete()
        val blob = "backup-secret".toByteArray()
        store().writeRaw(blob)
        val backup = File(file().path + ".bak")
        assertTrue(file().renameTo(backup))
        assertFalse(file().exists())
        assertArrayEquals(blob, loaded(store().read()))
        assertTrue("AtomicFile must restore base from .bak", file().exists())
    }

    @Test
    fun controllerSurvivesUnavailableIdentityAndRetriesWithoutWiping() {
        file().delete()
        val app = ApplicationProvider.getApplicationContext<OmamicApplication>()
        val blob = "paired-desktop-registry".toByteArray()
        store().writeRaw(blob)
        val bytesBefore = file().readBytes()
        var failing = true
        var factoryCalls = 0
        var factoryBytes: ByteArray? = null
        val controller =
            SessionController(
                app,
                dispatcher = Dispatchers.Unconfined,
                engineDispatcher = Dispatchers.IO,
                identityStore =
                    IdentityStore(
                        app,
                        keyProvider = {
                            if (failing) throw KeyStoreException("keystore locked") else key
                        },
                    ),
                engineFactory = { bytes, _: RegistryStorage ->
                    factoryCalls++
                    factoryBytes = bytes
                    FakePhoneEngine()
                },
            )

        await("identity unavailable") {
            factoryCalls == 0 && controller.view.value.messageKind == NoteKind.ERROR_TEXT
        }
        assertEquals(0, factoryCalls)
        assertTrue(file().exists())
        assertArrayEquals(bytesBefore, file().readBytes())
        assertNotNull(controller.view.value.message)

        failing = false
        controller.retryIdentityLoad()

        await("engine retry") { factoryCalls == 1 && controller.view.value.messageKind == null }
        assertEquals(1, factoryCalls)
        assertArrayEquals(blob, factoryBytes)
        controller.closeForTest()
    }
}
