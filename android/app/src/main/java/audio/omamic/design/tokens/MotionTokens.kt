package audio.omamic.design.tokens

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.ui.unit.dp

object MotionTokens {
    const val instant: Int = 80
    const val fast: Int = 150
    const val normal: Int = 220

    val easing = CubicBezierEasing(0.2f, 0f, 0f, 1f)

    const val disabledAlpha: Float = 0.40f
    const val buttonPressedScale: Float = 0.98f
    const val meterPeakHoldMillis: Long = 1200L
    const val meterPeakDecayDbPerSecond: Float = 24f
    const val meterClipThresholdDb: Float = -0.5f
    const val meterReadoutIntervalMillis: Long = 100L
    const val meterTraceSampleIntervalMillis: Long = 30L
    const val meterAttackMillis: Float = 18f
    const val meterReleaseMillis: Float = 180f
    const val clockTickMillis: Long = 1000L
    const val copiedBannerMillis: Long = 2000L
    const val faderDetentDeadband: Float = 0.03f

    val focusRingWidth = 2.dp
    val focusRingOffset = 2.dp
}
