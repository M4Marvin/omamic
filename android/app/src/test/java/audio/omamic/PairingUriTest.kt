package audio.omamic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairingUriTest {
    private val validFp = "a".repeat(64)

    @Test
    fun parsesHttpsAndCustomSchemePairingUris() {
        val httpsUri =
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.42&port=47165&fp=$validFp&name=Marvin%20PC"
        val parsed = PairingUriParser.parse(httpsUri)!!
        assertEquals(2, parsed.version)
        assertEquals("192.168.1.42", parsed.ip)
        assertEquals(47165, parsed.port)
        assertEquals(validFp, parsed.fingerprint)
        assertEquals("Marvin PC", parsed.name)
        assertEquals("192.168.1.42:47165", parsed.endpoint)

        val customUri =
            "omamic://pair#v=2&ip=10.0.0.5&port=47165&fp=${validFp.uppercase()}&name=Workstation"
        val parsedCustom = PairingUriParser.parse(customUri)!!
        assertEquals(validFp, parsedCustom.fingerprint)
        assertEquals("Workstation", parsedCustom.name)
    }

    @Test
    fun rejectsMalformedOrUnsafePairingUris() {
        assertNull(PairingUriParser.parse("https://evil.example/pair#v=2&ip=192.168.1.1&port=47165&fp=$validFp&name=PC"))
        // The superseded v1 wire version is rejected, not silently accepted.
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=1&ip=192.168.1.1&port=47165&fp=$validFp&name=PC"))
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=2&ip=0.0.0.0&port=47165&fp=$validFp&name=PC"))
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=2&ip=255.255.255.255&port=47165&fp=$validFp&name=PC"))
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.1&port=80&fp=$validFp&name=PC"))
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.1&port=47165&fp=short&name=PC"))
        assertNull(PairingUriParser.parse("https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.1&port=47165&fp=$validFp&name="))
    }
}
