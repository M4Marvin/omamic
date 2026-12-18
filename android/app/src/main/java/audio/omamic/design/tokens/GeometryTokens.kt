package audio.omamic.design.tokens

import androidx.compose.runtime.Immutable
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

@Immutable
data class SpaceTokens(
    val step1: Dp = 4.dp,
    val step2: Dp = 8.dp,
    val step3: Dp = 12.dp,
    val step4: Dp = 16.dp,
    val step5: Dp = 20.dp,
    val step6: Dp = 24.dp,
    val step8: Dp = 32.dp,
)

@Immutable
data class RadiusTokens(
    val none: Dp = 0.dp,
    val xs: Dp = 4.dp,
    val sm: Dp = 8.dp,
    val md: Dp = 12.dp,
    val lg: Dp = 16.dp,
    val xl: Dp = 20.dp,
    val full: Dp = 999.dp,
)

@Immutable
data class StrokeTokens(val hairline: Dp = 1.dp, val active: Dp = 2.dp, val graphic: Dp = 1.5.dp)

@Immutable
data class SizeTokens(
    val controlSm: Dp = 32.dp,
    val controlMd: Dp = 40.dp,
    val controlLg: Dp = 48.dp,
    val controlHero: Dp = 96.dp,
    val rowSingle: Dp = 52.dp,
    val rowDouble: Dp = 64.dp,
    val hitMin: Dp = 48.dp,
    val topBar: Dp = 56.dp,
    val iconSm: Dp = 16.dp,
    val iconMd: Dp = 20.dp,
    val iconLg: Dp = 24.dp,
    val iconDot: Dp = 8.dp,
    val statusDot: Dp = 6.dp,
    val statusDotLg: Dp = 10.dp,
    val switchTrackWidth: Dp = 52.dp,
    val switchTrackHeight: Dp = 32.dp,
    val switchThumb: Dp = 24.dp,
    val switchThumbInset: Dp = 4.dp,
    val sheetHandleWidth: Dp = 32.dp,
    val sheetHandleHeight: Dp = 4.dp,
    val meterHeightPrimary: Dp = 32.dp,
    val meterHeightCompact: Dp = 12.dp,
    val meterHistoryHeight: Dp = 96.dp,
    val meterScaleWidth: Dp = 28.dp,
    val meterScaleMinGap: Dp = 2.dp,
    val meterScopeMinHeight: Dp = 76.dp,
    val meterScopeCompactHeight: Dp = 64.dp,
    val meterSegmentGap: Dp = 2.dp,
    val meterSegmentGapCompact: Dp = 1.dp,
    val meterScaleTickHeight: Dp = 6.dp,
    val pcStripPadHeight: Dp = 44.dp,
    val deckStopKeyHeight: Dp = 40.dp,
    val telemetryFooterHeight: Dp = 44.dp,
    val patchPillHeight: Dp = 26.dp,
    val clipSlotWidth: Dp = 48.dp,
    val faderTrackHeight: Dp = 6.dp,
    val faderThumbWidth: Dp = 12.dp,
    val faderThumbHeight: Dp = 28.dp,
    val faderTickHeight: Dp = 4.dp,
    val faderDetentTickHeight: Dp = 8.dp,
    val signalLinkWidth: Dp = 14.dp,
    val signalArrowSize: Dp = 4.dp,
    val transportPadHeight: Dp = 72.dp,
    val themeSwatchHeight: Dp = 20.dp,
    val themeCardWidth: Dp = 132.dp,
    val eqCurveHeight: Dp = 56.dp,
    val channelPadHeight: Dp = 56.dp,
    val unpairedCardMaxWidth: Dp = 420.dp,
    val unpairedGraphicWidth: Dp = 148.dp,
    val unpairedGraphicHeight: Dp = 56.dp,
    val schematicPhoneWidth: Dp = 28.dp,
    val schematicPhoneHeight: Dp = 44.dp,
    val schematicMonitorWidth: Dp = 44.dp,
    val schematicMonitorHeight: Dp = 32.dp,
    val schematicStandWidth: Dp = 18.dp,
    val schematicStandHeight: Dp = 6.dp,
    val schematicNotchWidth: Dp = 8.dp,
    val schematicDashLength: Dp = 4.dp,
    val schematicDashGap: Dp = 3.dp,
    val schematicArrowSize: Dp = 4.dp,
    val schematicBridgeGap: Dp = 10.dp,
    val schematicInset: Dp = 6.dp,
    val schematicNotchInset: Dp = 5.dp,
    val brandMarkSm: Dp = 20.dp,
    val brandMarkMd: Dp = 24.dp,
    val brandMarkHero: Dp = 48.dp,
)

object GeometryTokens {
    val space = SpaceTokens()
    val radius = RadiusTokens()
    val stroke = StrokeTokens()
    val size = SizeTokens()

    const val offlineDeckAlpha: Float = 0.45f

    fun concentricRadius(outerRadius: Dp, innerPadding: Dp): Dp =
        maxOf(radius.xs, outerRadius - innerPadding)
}
