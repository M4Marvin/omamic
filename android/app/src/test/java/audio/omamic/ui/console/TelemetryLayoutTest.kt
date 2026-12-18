package audio.omamic.ui.console

import org.junit.Assert.assertEquals
import org.junit.Test

class TelemetryLayoutTest {
    @Test
    fun wrapsOnlyAtTokenBoundariesAndDropsTheSeparatorOnWrappedLines() {
        val lines =
            groupTelemetryTokens(
                tokenWidths = listOf(56, 56, 66),
                separatorWidth = 10,
                gap = 12,
                maxWidth = 236,
            )
        assertEquals(listOf(listOf(0, 1), listOf(2)), lines)
    }

    @Test
    fun keepsOneLineWhenAllTokensFit() {
        val lines =
            groupTelemetryTokens(
                tokenWidths = listOf(56, 56, 66),
                separatorWidth = 10,
                gap = 12,
                maxWidth = 246,
            )
        assertEquals(listOf(listOf(0, 1, 2)), lines)
    }

    @Test
    fun handlesSingleTokenAndEmptyInput() {
        assertEquals(emptyList<List<Int>>(), groupTelemetryTokens(emptyList(), 10, 12, 100))
        assertEquals(listOf(listOf(0)), groupTelemetryTokens(listOf(80), 10, 12, 100))
    }
}
