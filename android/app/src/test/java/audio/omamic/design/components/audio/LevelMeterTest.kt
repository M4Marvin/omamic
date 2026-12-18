package audio.omamic.design.components.audio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LevelMeterTest {
    @Test
    fun dbfsNormalizesAcrossTheMeterRangeAndClamps() {
        assertEquals(0f, dbfsToNormalized(METER_MIN_DBFS), 0.0001f)
        assertEquals(1f, dbfsToNormalized(METER_MAX_DBFS), 0.0001f)
        assertEquals(0.5f, dbfsToNormalized(-24f), 0.0001f)
        assertEquals(0.75f, dbfsToNormalized(-12f), 0.0001f)
        assertEquals(0.875f, dbfsToNormalized(-6f), 0.0001f)
        assertEquals(0f, dbfsToNormalized(-100f), 0f)
        assertEquals(1f, dbfsToNormalized(12f), 0f)
        assertEquals(0f, dbfsToNormalized(Float.NaN), 0f)
    }

    @Test
    fun linearLevelConvertsToDbfs() {
        assertEquals(0f, linearToDbfs(1f), 0.001f)
        assertEquals(-6.0206f, linearToDbfs(0.5f), 0.01f)
        assertEquals(METER_MIN_DBFS, linearToDbfs(0f), 0f)
        assertEquals(METER_MIN_DBFS, linearToDbfs(Float.NaN), 0f)
        assertEquals(-60f, linearToDbfs(0.001f), 0.01f)
        assertEquals(METER_MAX_DBFS, linearToDbfs(Float.POSITIVE_INFINITY), 0f)
    }

    @Test
    fun peakHoldsForTheHoldWindowThenDecays() {
        val ballistics = MeterBallistics()
        ballistics.update(-10f, 0L)
        assertEquals(-10f, ballistics.peakDbfs, 0.001f)

        ballistics.update(-30f, 1200L)
        assertEquals(-10f, ballistics.peakDbfs, 0.001f)

        ballistics.update(-30f, 1300L)
        assertEquals(-12.4f, ballistics.peakDbfs, 0.01f)

        ballistics.update(-40f, 2200L)
        assertEquals(-34f, ballistics.peakDbfs, 0.01f)

        ballistics.update(-40f, 3000L)
        assertEquals(-40f, ballistics.peakDbfs, 0.01f)
    }

    @Test
    fun peakRisesAboveTheDecayCurveAndRestartsTheHold() {
        val ballistics = MeterBallistics()
        ballistics.update(-10f, 0L)
        ballistics.update(-30f, 2000L)
        assertEquals(-10f - 24f * 0.8f, ballistics.peakDbfs, 0.01f)

        ballistics.update(-15f, 2100L)
        assertEquals(-15f, ballistics.peakDbfs, 0.001f)
        ballistics.update(-20f, 3300L)
        assertEquals(-15f, ballistics.peakDbfs, 0.001f)
        ballistics.update(-20f, 3400L)
        assertEquals(-17.4f, ballistics.peakDbfs, 0.01f)
    }

    @Test
    fun clipLatchRequiresRecoveryAfterClearing() {
        val ballistics = MeterBallistics()
        ballistics.update(-0.6f, 0L)
        assertFalse(ballistics.clipLatched)

        ballistics.update(-0.4f, 100L)
        assertTrue(ballistics.clipLatched)

        ballistics.clearClip()
        assertFalse(ballistics.clipLatched)

        ballistics.update(-0.4f, 200L)
        assertFalse(ballistics.clipLatched)

        ballistics.update(-1f, 2000L)
        assertFalse(ballistics.clipLatched)

        ballistics.update(-0.2f, 2100L)
        assertTrue(ballistics.clipLatched)
    }
}
