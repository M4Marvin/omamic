package audio.omamic.design.components

import audio.omamic.design.components.audio.selectScopeScaleMarks
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LevelMeterScaleTest {
    @Test
    fun tallPortraitHeightReturnsAllFourMarks() {
        val marks = selectScopeScaleMarks(availableHeightPx = 320, labelHeightPx = 30, minGapPx = 6)

        assertEquals(listOf(0f to "0", -6f to "-6", -12f to "-12", -24f to "-24"), marks)
    }

    @Test
    fun mediumHeightDropsMinusSixWhenZeroToMinusSixCollides() {
        // Total height 200 >= 4*30 + 3*6 = 138, but 0..-6 curve span is 0.125*200 = 25 < 36.
        // 0..-12 and -12..-24 spans are 0.25*200 = 50 >= 36, so 3 marks fit.
        val marks = selectScopeScaleMarks(availableHeightPx = 200, labelHeightPx = 30, minGapPx = 6)

        assertEquals(listOf(0f to "0", -12f to "-12", -24f to "-24"), marks)
    }

    @Test
    fun compactLandscapeHeightReturnsTwoNonCollidingMarks() {
        // Typical compact landscape inner scope (~48dp @ 3x = 144px, 11sp label ~36px, gap 6px).
        // 0..-12 span is 0.25*144 = 36 < 42, while 0..-24 span is 0.50*144 = 72 >= 42.
        val marks = selectScopeScaleMarks(availableHeightPx = 144, labelHeightPx = 36, minGapPx = 6)

        assertEquals(listOf(0f to "0", -24f to "-24"), marks)
    }

    @Test
    fun minimalHeightReturnsOnlyZeroMark() {
        val marks = selectScopeScaleMarks(availableHeightPx = 48, labelHeightPx = 30, minGapPx = 6)

        assertEquals(listOf(0f to "0"), marks)
    }

    @Test
    fun zeroNegativeAndTinyHeightsReturnEmpty() {
        assertTrue(
            selectScopeScaleMarks(availableHeightPx = 0, labelHeightPx = 30, minGapPx = 6).isEmpty()
        )
        assertTrue(
            selectScopeScaleMarks(availableHeightPx = -12, labelHeightPx = 30, minGapPx = 6)
                .isEmpty()
        )
        assertTrue(
            selectScopeScaleMarks(availableHeightPx = 29, labelHeightPx = 30, minGapPx = 6)
                .isEmpty()
        )
    }
}
