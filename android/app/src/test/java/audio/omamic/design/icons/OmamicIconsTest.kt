package audio.omamic.design.icons

import androidx.compose.ui.graphics.vector.ImageVector
import audio.omamic.design.tokens.GeometryTokens
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class OmamicIconsTest {
    private val allIcons: List<Pair<String, () -> ImageVector>> =
        listOf(
            "SlidersHorizontal" to { OmamicIcons.SlidersHorizontal },
            "CaretDown" to { OmamicIcons.CaretDown },
            "CaretUp" to { OmamicIcons.CaretUp },
            "CaretRight" to { OmamicIcons.CaretRight },
            "Microphone" to { OmamicIcons.Microphone },
            "MicrophoneSlash" to { OmamicIcons.MicrophoneSlash },
            "Headphones" to { OmamicIcons.Headphones },
            "SpeakerHigh" to { OmamicIcons.SpeakerHigh },
            "X" to { OmamicIcons.X },
            "ArrowClockwise" to { OmamicIcons.ArrowClockwise },
            "Copy" to { OmamicIcons.Copy },
            "Check" to { OmamicIcons.Check },
            "Warning" to { OmamicIcons.Warning },
            "Desktop" to { OmamicIcons.Desktop },
            "Usb" to { OmamicIcons.Usb },
        )

    @Test
    fun allIconsHaveExpectedViewportSizeNodesAndCachedInstances() {
        assertEquals(15, allIcons.size)

        for ((name, provider) in allIcons) {
            val first = provider()
            val second = provider()

            assertEquals("$name viewportWidth", 256f, first.viewportWidth, 0f)
            assertEquals("$name viewportHeight", 256f, first.viewportHeight, 0f)
            assertEquals("$name defaultWidth", GeometryTokens.size.iconLg, first.defaultWidth)
            assertEquals("$name defaultHeight", GeometryTokens.size.iconLg, first.defaultHeight)
            assertTrue("$name root should have nodes", first.root.size > 0)
            assertSame("$name should return cached instance", first, second)
        }
    }
}
