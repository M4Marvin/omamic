package audio.omamic

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import android.util.Log
import audio.omamic.native.Failure
import audio.omamic.native.RegistryStorage
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** A sealed identity load: only Loaded and MissingOrCorrupt may reach the engine. */
internal sealed interface IdentityLoadResult {
    data class Loaded(val bytes: ByteArray) : IdentityLoadResult

    data object MissingOrCorrupt : IdentityLoadResult

    data class Unavailable(val cause: Throwable) : IdentityLoadResult
}

/**
 * App-private, backup-excluded, atomic ciphertext. Keys never leave Keystore. TLS signing is native
 * software signing; this does NOT claim hardware TLS keys. The plaintext is the native engine's
 * registry blob, which only the engine reads and changes; this store is a pure encrypted blob
 * holder implementing [RegistryStorage] for it.
 */
internal class IdentityStore(
    context: Context,
    private val keyProvider: () -> SecretKey = ::identityKey,
    private val file: AtomicFile = AtomicFile(File(context.noBackupFilesDir, "identity.gcm")),
) : RegistryStorage {
    companion object {
        private val monitor = Any()
    }

    private fun discardCorrupt(reason: String, cause: Throwable? = null) {
        Log.e("OmamicStore", "$reason; regenerating identity", cause)
        runCatching { file.delete() }
            .onFailure { Log.w("OmamicStore", "could not delete damaged identity.gcm", it) }
    }

    private fun readLocked(): IdentityLoadResult {
        // A crash mid-write leaves only the .bak; openRead restores it.
        val baseExists = file.baseFile.exists()
        val bakExists = File(file.baseFile.path + ".bak").exists()
        if (!baseExists && !bakExists) {
            return IdentityLoadResult.MissingOrCorrupt
        }
        val minCiphertext = IV_BYTES + TAG_BITS / 8
        val bytes =
            try {
                file.openRead().use {
                    val fileSize = it.channel.size()
                    if (fileSize < minCiphertext || fileSize > MAX_CIPHERTEXT) {
                        discardCorrupt("invalid protected identity size=$fileSize")
                        return IdentityLoadResult.MissingOrCorrupt
                    }
                    it.readBytes()
                }
            } catch (e: java.io.FileNotFoundException) {
                // File or .bak existed milliseconds ago: on Android FileNotFoundException
                // also signals permission/locking/unreadable existing file. NEVER overwrite!
                Log.e("OmamicStore", "existing identity file unreadable; keeping identity.gcm", e)
                return IdentityLoadResult.Unavailable(e)
            } catch (e: IOException) {
                Log.e("OmamicStore", "transient identity read failure; keeping identity.gcm", e)
                return IdentityLoadResult.Unavailable(e)
            } catch (e: RuntimeException) {
                Log.e("OmamicStore", "identity read failed; keeping identity.gcm", e)
                return IdentityLoadResult.Unavailable(e)
            }
        if (bytes.size < minCiphertext || bytes.size > MAX_CIPHERTEXT) {
            discardCorrupt("invalid protected identity length=${bytes.size}")
            return IdentityLoadResult.MissingOrCorrupt
        }
        val cipher =
            try {
                Cipher.getInstance("AES/GCM/NoPadding")
            } catch (e: GeneralSecurityException) {
                Log.e("OmamicStore", "identity cipher unavailable; keeping identity.gcm", e)
                return IdentityLoadResult.Unavailable(e)
            } catch (e: RuntimeException) {
                Log.e("OmamicStore", "identity cipher unavailable; keeping identity.gcm", e)
                return IdentityLoadResult.Unavailable(e)
            }
        try {
            cipher.init(
                Cipher.DECRYPT_MODE,
                keyProvider(),
                GCMParameterSpec(TAG_BITS, bytes, 0, IV_BYTES),
            )
        } catch (e: GeneralSecurityException) {
            Log.e("OmamicStore", "identity Keystore init failed; keeping identity.gcm", e)
            return IdentityLoadResult.Unavailable(e)
        } catch (e: IOException) {
            Log.e("OmamicStore", "identity Keystore init failed; keeping identity.gcm", e)
            return IdentityLoadResult.Unavailable(e)
        } catch (e: RuntimeException) {
            Log.e("OmamicStore", "identity Keystore init failed; keeping identity.gcm", e)
            return IdentityLoadResult.Unavailable(e)
        }
        return try {
            IdentityLoadResult.Loaded(cipher.doFinal(bytes, IV_BYTES, bytes.size - IV_BYTES))
        } catch (e: AEADBadTagException) {
            discardCorrupt("corrupt identity.gcm failed GCM authentication", e)
            IdentityLoadResult.MissingOrCorrupt
        } catch (e: GeneralSecurityException) {
            Log.e("OmamicStore", "identity decryption failed; keeping identity.gcm", e)
            IdentityLoadResult.Unavailable(e)
        } catch (e: RuntimeException) {
            Log.e("OmamicStore", "identity decryption failed; keeping identity.gcm", e)
            IdentityLoadResult.Unavailable(e)
        }
    }

    private fun write(registry: ByteArray) {
        require(registry.size <= MAX_STORED) { "stored registry exceeds ${MAX_STORED} bytes" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, keyProvider())
        val payload = cipher.iv + cipher.doFinal(registry)
        // AtomicFile renames on finish, and the fsync makes the bytes durable:
        // a crash can no longer leave a truncated identity that never decrypts.
        val stream = file.startWrite()
        try {
            stream.write(payload)
            stream.flush()
            stream.fd.sync()
            file.finishWrite(stream)
        } catch (e: Exception) {
            file.failWrite(stream)
            throw e
        }
    }

    /** The sealed stored identity; only Loaded/MissingOrCorrupt may reach the engine. */
    fun read(): IdentityLoadResult = synchronized(monitor) { readLocked() }

    /** Replaces the stored blob; the engine computed it. Throws on oversize/IO failure. */
    fun writeRaw(bytes: ByteArray) = synchronized(monitor) { write(bytes) }

    /** The engine-facing adapter: every persist failure surfaces as `Failure.Internal`. */
    override fun save(blob: ByteArray) {
        try {
            writeRaw(blob)
        } catch (e: Exception) {
            throw Failure.Internal(e.message ?: e.javaClass.simpleName)
        }
    }

    fun asRegistryStorage(): RegistryStorage = this
}

internal const val MAX_STORED = 524_288

/** The GCM nonce Keystore generates, stored before the ciphertext. */
private const val IV_BYTES = 12
private const val TAG_BITS = 128
internal const val MAX_CIPHERTEXT = MAX_STORED + IV_BYTES + (TAG_BITS / 8)

private fun identityKey(): SecretKey {
    val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (store.getKey("omamic.identity", null) as? SecretKey)?.let {
        return it
    }
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
        init(
            KeyGenParameterSpec.Builder(
                    "omamic.identity",
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setRandomizedEncryptionRequired(true)
                .build()
        )
        generateKey()
    }
}
