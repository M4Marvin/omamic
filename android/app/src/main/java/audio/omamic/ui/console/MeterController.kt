package audio.omamic.ui.console

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import audio.omamic.SessionController
import audio.omamic.design.components.audio.LEVEL_SCOPE_SAMPLES
import audio.omamic.design.components.audio.METER_MAX_DBFS
import audio.omamic.design.components.audio.METER_MIN_DBFS
import audio.omamic.design.components.audio.MeterBallistics
import audio.omamic.design.components.audio.linearToDbfs
import audio.omamic.design.tokens.MotionTokens

internal class MeterController {
    private val levelDb = mutableFloatStateOf(METER_MIN_DBFS)
    private val peakDb = mutableFloatStateOf(METER_MIN_DBFS)
    private val readoutDb = mutableFloatStateOf(METER_MIN_DBFS)
    private val historyVersion = mutableIntStateOf(0)
    private var lastReadoutMillis = Long.MIN_VALUE
    private val ballistics = MeterBallistics()
    private val history = MeterHistory()

    var clipLatched by mutableStateOf(false)
        private set

    fun levelDbfs(): Float = levelDb.floatValue

    fun peakDbfs(): Float = peakDb.floatValue

    fun readoutDbfs(): Float = readoutDb.floatValue

    fun historyVersion(): Int = historyVersion.intValue

    fun historySampleAt(index: Int): Float = history.sampleAt(index)

    fun update(linearLevel: Float?, nowMillis: Long) {
        updateNanos(linearLevel, nowMillis * 1_000_000L)
    }

    fun updateNanos(linearLevel: Float?, nowNanos: Long) {
        val nowMillis = nowNanos / 1_000_000L
        val rawDb = linearLevel?.let(::linearToDbfs)
        ballistics.updateNanos(rawDb, nowNanos)
        levelDb.floatValue = ballistics.levelDbfs
        peakDb.floatValue = ballistics.peakDbfs
        if (clipLatched != ballistics.clipLatched) clipLatched = ballistics.clipLatched
        if (
            rawDb == null ||
                lastReadoutMillis == Long.MIN_VALUE ||
                nowMillis < lastReadoutMillis ||
                nowMillis - lastReadoutMillis >= MotionTokens.meterReadoutIntervalMillis
        ) {
            readoutDb.floatValue = ballistics.peakDbfs
            lastReadoutMillis = nowMillis
        }
        val historyChanged =
            if (rawDb == null) {
                history.clear()
            } else {
                history.record(ballistics.levelDbfs, nowMillis)
            }
        if (historyChanged) historyVersion.intValue += 1
    }

    fun clearClip() {
        ballistics.clearClip()
        clipLatched = false
    }
}

internal class MeterHistory(
    private val capacity: Int = LEVEL_SCOPE_SAMPLES,
    private val intervalMillis: Long = MotionTokens.meterTraceSampleIntervalMillis,
) {
    init {
        require(capacity > 0) { "Meter history capacity must be positive" }
    }

    private val samples = FloatArray(capacity) { METER_MIN_DBFS }
    private var nextWrite = 0
    private var count = 0
    private var lastSampleMillis = Long.MIN_VALUE

    fun record(dbfs: Float, nowMillis: Long): Boolean {
        if (
            lastSampleMillis != Long.MIN_VALUE &&
                nowMillis >= lastSampleMillis &&
                nowMillis - lastSampleMillis < intervalMillis
        ) {
            return false
        }
        samples[nextWrite] = dbfs.coerceIn(METER_MIN_DBFS, METER_MAX_DBFS)
        nextWrite = (nextWrite + 1) % capacity
        count = (count + 1).coerceAtMost(capacity)
        lastSampleMillis = nowMillis
        return true
    }

    fun sampleAt(displayIndex: Int): Float {
        if (displayIndex !in 0 until capacity) return METER_MIN_DBFS
        if (displayIndex < capacity - count) return METER_MIN_DBFS
        val chronological = displayIndex - (capacity - count)
        return samples[(nextWrite - count + chronological + capacity) % capacity]
    }

    fun clear(): Boolean {
        if (count == 0) return false
        samples.fill(METER_MIN_DBFS)
        nextWrite = 0
        count = 0
        lastSampleMillis = Long.MIN_VALUE
        return true
    }
}

@Composable
internal fun rememberMeterController(
    controller: SessionController,
    active: Boolean,
): MeterController {
    val meter = remember { MeterController() }
    val activeState = rememberUpdatedState(active)
    LaunchedEffect(controller) {
        while (true) {
            withFrameNanos { now ->
                val level = if (activeState.value) controller.microphoneLevel() else null
                meter.updateNanos(level, now)
            }
        }
    }
    return meter
}
