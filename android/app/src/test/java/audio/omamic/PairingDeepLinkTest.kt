package audio.omamic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairingDeepLinkTest {
    private val fp = "a".repeat(64)
    private val canonical =
        "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$fp&name=Marvin%20PC"

    @Test
    fun canonicalHttpsFragmentUriParses() {
        val parsed = PairingUriParser.parse(canonical)
        requireNotNull(parsed)
        assertEquals("192.168.1.42:47165", parsed.endpoint)
        assertEquals(64, parsed.fingerprint.length)
    }

    @Test
    fun legacyCustomSchemeAndQueryFormsAreRejected() {
        assertNull(
            PairingUriParser.parse(
                canonical.replace("https://omamic.m4marvin.com/pair#", "omamic://pair#")
            )
        )
        assertNull(PairingUriParser.parse(canonical.replace("pair#", "pair?")))
        assertNull(PairingUriParser.parse(canonical.replace("pair#", "PAIR#")))
    }

    @Test
    fun missingOrMalformedFieldsAreRejected() {
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$fp"
            )
        )
        assertNull(
            PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=3&port=47165&fp=$fp&name=PC")
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&fp=$fp&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=short&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$fp&name=Bad%ZZ"
            )
        )
    }
}
