package audio.omamic.ui.console

import audio.omamic.design.components.audio.LEVEL_SCOPE_SAMPLES
import audio.omamic.design.components.audio.METER_MIN_DBFS
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MeterHistoryTest {
    @Test
    fun samplesAlignRightUntilFullThenEvictOldest() {
        val history = MeterHistory(capacity = 4)
        assertFalse(history.clear())
        assertTrue(history.record(-10f, 0L))
        assertFalse(history.record(-20f, 10L))
        assertTrue(history.record(-20f, 30L))
        assertEquals(METER_MIN_DBFS, history.sampleAt(0), 0f)
        assertEquals(METER_MIN_DBFS, history.sampleAt(1), 0f)
        assertEquals(-10f, history.sampleAt(2), 0f)
        assertEquals(-20f, history.sampleAt(3), 0f)

        assertTrue(history.record(-30f, 60L))
        assertTrue(history.record(-40f, 90L))
        assertTrue(history.record(-35f, 120L))
        assertEquals(-20f, history.sampleAt(0), 0f)
        assertEquals(-30f, history.sampleAt(1), 0f)
        assertEquals(-40f, history.sampleAt(2), 0f)
        assertEquals(-35f, history.sampleAt(3), 0f)
    }

    @Test
    fun clearRestoresFlatBaselineAndClampsSamples() {
        val history = MeterHistory(capacity = 4)
        history.record(12f, 0L)
        history.record(-100f, 30L)
        assertEquals(0f, history.sampleAt(2), 0f)
        assertEquals(METER_MIN_DBFS, history.sampleAt(3), 0f)
        assertTrue(history.clear())
        assertEquals(METER_MIN_DBFS, history.sampleAt(3), 0f)
        assertFalse(history.clear())
    }

    @Test
    fun controllerAppliesBallisticsClipsAtHalfDbBelowZeroAndResetsOnNull() {
        val controller = MeterController()
        controller.updateNanos(0.01f, 0L)
        assertEquals(-40f, controller.levelDbfs(), 0.01f)

        controller.updateNanos(0.943f, 18_000_000L)
        assertFalse(controller.clipLatched)
        assertTrue(controller.levelDbfs() > -40f && controller.levelDbfs() < -0.51f)

        controller.updateNanos(0.945f, 36_000_000L)
        assertTrue(controller.clipLatched)

        controller.updateNanos(null, 54_000_000L)
        assertEquals(METER_MIN_DBFS, controller.levelDbfs(), 0f)
        assertEquals(METER_MIN_DBFS, controller.peakDbfs(), 0f)
        assertEquals(METER_MIN_DBFS, controller.readoutDbfs(), 0f)
        assertFalse(controller.clipLatched)
        assertEquals(METER_MIN_DBFS, controller.historySampleAt(LEVEL_SCOPE_SAMPLES - 1), 0f)
    }
}
