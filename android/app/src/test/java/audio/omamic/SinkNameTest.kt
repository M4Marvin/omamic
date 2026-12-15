package audio.omamic

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SinkNameTest {
    @Test
    fun theHardwareBoilerplateComesOutAndTheIdMovesToTheSecondLine() {
        val (title, subtitle) =
            formatSinkName(
                "GB206 High Definition Audio Controller Digital Stereo (HDMI) [GO27QDOLD280]"
            )
        assertEquals("GB206 (HDMI)", title)
        assertEquals("GO27QDOLD280", subtitle)
    }

    @Test
    fun anAnalogNameIsCleanedWithoutAnId() {
        val (title, subtitle) = formatSinkName("Built-in Audio Analog Stereo")
        assertEquals("Built-in Audio", title)
        assertNull(subtitle)
    }

    @Test
    fun anAlreadyCleanNamePassesThrough() {
        assertEquals("USB headset" to null, formatSinkName("USB headset"))
    }

    @Test
    fun anAllBoilerplateNameFallsBackToTheRaw() {
        val (title, subtitle) = formatSinkName("Digital Stereo [FOO]")
        assertEquals("Digital Stereo [FOO]", title)
        assertEquals("FOO", subtitle)
    }
}
