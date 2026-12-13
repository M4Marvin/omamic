package audio.omamic

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Only the in-app camera scanner may skip the 6-digit SAS comparison: a deep
 * link from chat or a browser must never pin a computer silently.
 */
class PairingTrustTest {
    private val fingerprint = "a".repeat(64)
    private val token = "b".repeat(32)

    @Test
    fun deepLinksAlwaysRequireTheCode() {
        assertFalse(trustedFromCameraQr(false, token, fingerprint))
        assertFalse(trustedFromCameraQr(false, null, fingerprint))
    }

    @Test
    fun onlyACameraScanWithTokenAndFingerprintIsTrusted() {
        assertTrue(trustedFromCameraQr(true, token, fingerprint))
        assertFalse(trustedFromCameraQr(true, null, fingerprint))
        assertFalse(trustedFromCameraQr(true, token, "short"))
    }
}
