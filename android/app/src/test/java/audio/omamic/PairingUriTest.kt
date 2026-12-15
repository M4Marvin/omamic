package audio.omamic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairingUriTest {
    private val validFp = "a".repeat(64)
    private val validToken = "0123456789abcdef0123456789abcdef"

    @Test
    fun parsesCanonicalV3PairingUris() {
        val httpsUri =
            "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=$validFp&name=Marvin%20PC"
        val parsed = PairingUriParser.parse(httpsUri)!!
        assertEquals(3, parsed.version)
        assertEquals("192.168.1.42", parsed.ip)
        assertEquals(47165, parsed.port)
        assertEquals(validFp, parsed.fingerprint)
        assertEquals("Marvin PC", parsed.name)
        assertEquals("192.168.1.42:47165", parsed.endpoint)
        assertNull(parsed.token)

        val withToken =
            "https://omamic.m4marvin.com/pair#v=3&ip=10.0.0.5&port=47165&fp=$validFp&name=Workstation&t=$validToken"
        val parsedToken = PairingUriParser.parse(withToken)!!
        assertEquals("10.0.0.5:47165", parsedToken.endpoint)
        assertEquals(validToken, parsedToken.token)
    }

    @Test
    fun rejectsMalformedOrSupersededPairingUris() {
        assertNull(
            PairingUriParser.parse(
                "https://evil.example/pair#v=3&ip=192.168.1.1&port=47165&fp=$validFp&name=PC"
            )
        )
        // The superseded v2 wire version and legacy scheme are rejected, not silently accepted.
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.1&port=47165&fp=$validFp&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "omamic://pair#v=3&ip=192.168.1.1&port=47165&fp=$validFp&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=0.0.0.0&port=47165&fp=$validFp&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.1&port=80&fp=$validFp&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.1&port=47165&fp=${validFp.uppercase()}&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.1&port=47165&fp=short&name=PC"
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.1&port=47165&fp=$validFp&name="
            )
        )
        assertNull(
            PairingUriParser.parse(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.1&port=47165&fp=$validFp&name=PC&t=${validToken.uppercase()}"
            )
        )
    }
}
