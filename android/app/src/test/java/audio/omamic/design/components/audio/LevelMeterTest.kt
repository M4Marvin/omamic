package audio.omamic.design.components.audio

import audio.omamic.design.tokens.MotionTokens
import kotlin.math.exp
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

    @Test
    fun clipThresholdMatchesMotionTokensHalfDbBelowZero() {
        val ballistics = MeterBallistics()
        ballistics.update(MotionTokens.meterClipThresholdDb - 0.01f, 0L)
        assertFalse(ballistics.clipLatched)

        ballistics.update(MotionTokens.meterClipThresholdDb, 100L)
        assertTrue(ballistics.clipLatched)
    }

    @Test
    fun attackAndReleaseFollowExponentialBallistics() {
        val attack = MeterBallistics()
        attack.updateNanos(-40f, 0L)
        assertEquals(-40f, attack.levelDbfs, 0.001f)

        attack.updateNanos(-10f, 18_000_000L)
        val oneTimeConstant = 1f - exp(-1f)
        assertEquals(-40f + 30f * oneTimeConstant, attack.levelDbfs, 0.01f)

        val release = MeterBallistics()
        release.updateNanos(-10f, 0L)
        release.updateNanos(-40f, 18_000_000L)
        val fastReleaseDelta = -10f - release.levelDbfs
        assertTrue(fastReleaseDelta < 5f)

        val releaseTc = MeterBallistics()
        releaseTc.updateNanos(-10f, 0L)
        releaseTc.updateNanos(-40f, 180_000_000L)
        assertEquals(-10f - 30f * oneTimeConstant, releaseTc.levelDbfs, 0.01f)
    }

    @Test
    fun nullInputResetsLevelPeakAndClip() {
        val ballistics = MeterBallistics()
        ballistics.updateNanos(-0.2f, 1_000_000L)
        assertTrue(ballistics.clipLatched)
        assertEquals(-0.2f, ballistics.levelDbfs, 0.001f)

        ballistics.updateNanos(null, 2_000_000L)
        assertEquals(METER_MIN_DBFS, ballistics.levelDbfs, 0f)
        assertEquals(METER_MIN_DBFS, ballistics.peakDbfs, 0f)
        assertFalse(ballistics.clipLatched)
    }
}
