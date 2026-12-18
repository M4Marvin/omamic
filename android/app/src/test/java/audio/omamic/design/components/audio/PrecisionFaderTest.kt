package audio.omamic.design.components.audio

import org.junit.Assert.assertEquals
import org.junit.Test

class PrecisionFaderTest {
    @Test
    fun rangeIsClamped() {
        val model = FaderModel(-12f, 12f, detentValue = 0f, defaultValue = 0f)
        assertEquals(-12f, model.clamp(-40f), 0f)
        assertEquals(12f, model.clamp(40f), 0f)
        assertEquals(-12f, model.valueAtFraction(-1f), 0f)
        assertEquals(12f, model.valueAtFraction(2f), 0f)
    }

    @Test
    fun detentSnapsWithinDeadbandAndReleasesOutsideIt() {
        val model = FaderModel(-12f, 12f, detentValue = 0f, defaultValue = 0f)
        assertEquals(0f, model.snap(0.7f), 0f)
        assertEquals(0f, model.snap(-0.7f), 0f)
        assertEquals(0.8f, model.snap(0.8f), 0f)
        assertEquals(-0.8f, model.snap(-0.8f), 0f)
        assertEquals(0f, model.valueAtFraction(0.5f), 0f)
        assertEquals(0f, model.valueAtFraction(0.53f), 0.0001f)
        assertEquals(0.744f, model.valueAtFraction(0.531f), 0.001f)
    }

    @Test
    fun doubleTapResetReturnsTheDefaultValue() {
        val bipolar = FaderModel(-12f, 12f, detentValue = 0f, defaultValue = 0f)
        assertEquals(0f, bipolar.reset(), 0f)

        val unipolar = FaderModel(0f, 100f, detentValue = null, defaultValue = 75f)
        assertEquals(75f, unipolar.reset(), 0f)

        val detentedUnipolar = FaderModel(0f, 100f, detentValue = 100f, defaultValue = 100f)
        assertEquals(100f, detentedUnipolar.reset(), 0f)
    }
}
