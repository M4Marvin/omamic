package audio.omamic.ui.sheets

import org.junit.Assert.assertEquals
import org.junit.Test

class PairingCodeFormatTest {
    @Test
    fun formatsEngineSpaceSeparatedCode() {
        assertEquals("205 · 824", formatPairingCode("205 824"))
    }

    @Test
    fun formatsCompactCode() {
        assertEquals("205 · 824", formatPairingCode("205824"))
    }

    @Test
    fun leavesUnexpectedShapeAlone() {
        assertEquals("205", formatPairingCode("205"))
    }
}
