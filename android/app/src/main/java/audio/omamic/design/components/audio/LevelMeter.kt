package audio.omamic.design.components.audio

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Constraints
import audio.omamic.design.components.focusRing
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import kotlin.math.ceil
import kotlin.math.log10
import kotlin.math.roundToInt

const val METER_MIN_DBFS: Float = -48f
const val METER_MAX_DBFS: Float = 0f
const val LEVEL_SCOPE_SAMPLES: Int = 96

private const val SEGMENT_COUNT = 48
private const val HOT_ZONE_DB = -6f
private const val CLIP_ZONE_DB = -1f

enum class LevelMeterVariant {
    PRIMARY,
    COMPACT,
}

fun dbfsToNormalized(dbfs: Float): Float {
    if (dbfs.isNaN()) return 0f
    return ((dbfs - METER_MIN_DBFS) / (METER_MAX_DBFS - METER_MIN_DBFS)).coerceIn(0f, 1f)
}

fun linearToDbfs(linear: Float): Float =
    when {
        linear.isNaN() || linear <= 0f -> METER_MIN_DBFS
        linear == Float.POSITIVE_INFINITY -> METER_MAX_DBFS
        else -> 20f * log10(linear)
    }

class MeterBallistics(
    private val holdMillis: Long = MotionTokens.meterPeakHoldMillis,
    private val decayDbPerSecond: Float = MotionTokens.meterPeakDecayDbPerSecond,
    private val clipThresholdDb: Float = MotionTokens.meterClipThresholdDb,
) {
    var peakDbfs: Float = METER_MIN_DBFS
        private set

    var clipLatched: Boolean = false
        private set

    private var lastUpdateMillis: Long? = null
    private var holdUntilMillis: Long = 0L
    private var clipArmed: Boolean = true

    fun update(levelDbfs: Float, nowMillis: Long) {
        val level = clampDb(levelDbfs)
        val previous = lastUpdateMillis
        if (previous == null || nowMillis < previous) {
            peakDbfs = level
            holdUntilMillis = nowMillis + holdMillis
        } else if (level >= peakDbfs) {
            peakDbfs = level
            holdUntilMillis = nowMillis + holdMillis
        } else {
            val decayStart = maxOf(previous, holdUntilMillis)
            if (nowMillis > decayStart) {
                val decayed = peakDbfs - decayDbPerSecond * ((nowMillis - decayStart) / 1000f)
                if (level >= decayed) {
                    peakDbfs = level
                    holdUntilMillis = nowMillis + holdMillis
                } else {
                    peakDbfs = decayed
                }
            }
        }
        lastUpdateMillis = nowMillis
        if (peakDbfs < clipThresholdDb) clipArmed = true
        if (clipArmed && peakDbfs >= clipThresholdDb) {
            clipLatched = true
            clipArmed = false
        }
    }

    fun clearClip() {
        clipLatched = false
    }

    fun reset() {
        peakDbfs = METER_MIN_DBFS
        clipLatched = false
        clipArmed = true
        lastUpdateMillis = null
        holdUntilMillis = 0L
    }
}

private fun clampDb(dbfs: Float): Float =
    if (dbfs.isNaN()) METER_MIN_DBFS else dbfs.coerceIn(METER_MIN_DBFS, METER_MAX_DBFS)

private val scaleMarks =
    listOf(
        METER_MIN_DBFS to "-48",
        -24f to "-24",
        -12f to "-12",
        HOT_ZONE_DB to "-6",
        METER_MAX_DBFS to "0",
    )

@Composable
fun LevelMeter(
    levelDbfsProvider: () -> Float,
    peakDbfsProvider: () -> Float,
    modifier: Modifier = Modifier,
    muted: Boolean = false,
    variant: LevelMeterVariant = LevelMeterVariant.PRIMARY,
    clipLatched: Boolean = false,
    onClearClip: (() -> Unit)? = null,
    hapticsEnabled: Boolean = true,
    showClipBadge: Boolean = true,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val clearEnabled = clipLatched && onClearClip != null
    val railHeight =
        if (variant == LevelMeterVariant.PRIMARY) GeometryTokens.size.meterHeightPrimary
        else GeometryTokens.size.meterHeightCompact
    val segmentGap =
        if (variant == LevelMeterVariant.PRIMARY) GeometryTokens.size.meterSegmentGap
        else GeometryTokens.size.meterSegmentGapCompact
    val rootModifier =
        modifier
            .fillMaxWidth()
            .then(
                if (clearEnabled) {
                    Modifier.clickable(
                            interactionSource = interactionSource,
                            indication = null,
                            role = Role.Button,
                        ) {
                            onClearClip.invoke()
                            if (hapticsEnabled) view.performDetentHaptic()
                        }
                        .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                } else {
                    Modifier
                }
            )
    Column(modifier = rootModifier) {
        if (showClipBadge && clipLatched) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                Box(
                    modifier =
                        Modifier.clip(RoundedCornerShape(GeometryTokens.radius.xs))
                            .background(colors.status.dangerSubtle)
                            .padding(
                                horizontal = GeometryTokens.space.step2,
                                vertical = GeometryTokens.space.step1,
                            )
                ) {
                    Text(text = "CLIP", style = TypeTokens.monoMicro, color = colors.status.danger)
                }
            }
            Spacer(Modifier.height(GeometryTokens.space.step1))
        }
        val railModifier =
            if (variant == LevelMeterVariant.PRIMARY) {
                val railShape = RoundedCornerShape(GeometryTokens.radius.sm)
                Modifier.fillMaxWidth()
                    .clip(railShape)
                    .background(colors.bg.surfaceSubtle)
                    .border(GeometryTokens.stroke.hairline, colors.border.subtle, railShape)
                    .padding(vertical = GeometryTokens.space.step1)
            } else {
                Modifier.fillMaxWidth()
            }
        Box(modifier = railModifier) {
            Canvas(modifier = Modifier.fillMaxWidth().height(railHeight)) {
                val level = levelDbfsProvider()
                val peak = peakDbfsProvider()
                val gapPx = segmentGap.toPx()
                val segmentWidth = (size.width - gapPx * (SEGMENT_COUNT - 1)) / SEGMENT_COUNT
                if (segmentWidth <= 0f) return@Canvas
                val corner = GeometryTokens.radius.xs.toPx()
                val litCount =
                    ceil(dbfsToNormalized(level) * SEGMENT_COUNT).toInt().coerceIn(0, SEGMENT_COUNT)
                val peakCount =
                    ceil(dbfsToNormalized(peak) * SEGMENT_COUNT).toInt().coerceIn(0, SEGMENT_COUNT)
                fun zoneColor(index: Int): androidx.compose.ui.graphics.Color {
                    if (muted) return colors.border.strong
                    val segmentDb =
                        METER_MIN_DBFS + (METER_MAX_DBFS - METER_MIN_DBFS) * index / SEGMENT_COUNT
                    return when {
                        segmentDb >= CLIP_ZONE_DB -> colors.status.danger
                        segmentDb >= HOT_ZONE_DB -> colors.status.warning
                        else -> colors.accent.primary
                    }
                }
                val unlit =
                    if (variant == LevelMeterVariant.PRIMARY) colors.border.subtle
                    else colors.bg.surfaceSubtle
                for (index in 0 until SEGMENT_COUNT) {
                    val left = index * (segmentWidth + gapPx)
                    val color = if (index < litCount) zoneColor(index) else unlit
                    drawRoundRect(
                        color = color,
                        topLeft = Offset(left, 0f),
                        size = Size(segmentWidth, size.height),
                        cornerRadius = CornerRadius(corner, corner),
                    )
                }
                if (peakCount > litCount) {
                    val index = peakCount - 1
                    val left = index * (segmentWidth + gapPx)
                    drawRoundRect(
                        color = zoneColor(index),
                        topLeft = Offset(left, 0f),
                        size = Size(segmentWidth, size.height),
                        cornerRadius = CornerRadius(corner, corner),
                    )
                }
            }
        }
        if (variant == LevelMeterVariant.PRIMARY) {
            Spacer(Modifier.height(GeometryTokens.space.step1))
            Canvas(
                modifier = Modifier.fillMaxWidth().height(GeometryTokens.size.meterScaleTickHeight)
            ) {
                val stroke = GeometryTokens.stroke.hairline.toPx()
                for ((db, _) in scaleMarks) {
                    val x =
                        (size.width * dbfsToNormalized(db)).coerceIn(
                            stroke / 2f,
                            size.width - stroke / 2f,
                        )
                    drawLine(
                        color = colors.border.default,
                        start = Offset(x, 0f),
                        end = Offset(x, size.height),
                        strokeWidth = stroke,
                    )
                }
            }
            Spacer(Modifier.height(GeometryTokens.space.step1))
            ScaleLabels(modifier = Modifier.fillMaxWidth())
        }
    }
}

@Composable
fun LevelScope(
    historySampleAt: (Int) -> Float,
    historyVersion: () -> Int,
    modifier: Modifier = Modifier,
    muted: Boolean = false,
) {
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    Box(
        modifier =
            modifier
                .clip(shape)
                .background(colors.bg.surfaceSubtle)
                .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
    ) {
        Canvas(
            modifier =
                Modifier.fillMaxSize()
                    .padding(
                        horizontal = GeometryTokens.space.step1,
                        vertical = GeometryTokens.space.step2,
                    )
        ) {
            historyVersion()
            val width = size.width
            val height = size.height
            if (width <= 0f || height <= 0f) return@Canvas
            val hairline = GeometryTokens.stroke.hairline.toPx()
            val referenceColor = colors.border.default
            for (db in listOf(-24f, -12f, -6f)) {
                val y = height * (1f - dbfsToNormalized(db))
                drawLine(
                    color = referenceColor,
                    start = Offset(0f, y),
                    end = Offset(width, y),
                    strokeWidth = hairline,
                )
            }
            drawLine(
                color = referenceColor,
                start = Offset(0f, height - hairline / 2f),
                end = Offset(width, height - hairline / 2f),
                strokeWidth = hairline,
            )
            val gap = GeometryTokens.size.meterSegmentGap.toPx()
            val barWidth = (width - gap * (LEVEL_SCOPE_SAMPLES - 1)) / LEVEL_SCOPE_SAMPLES
            if (barWidth <= 0f) return@Canvas
            val corner = minOf(GeometryTokens.radius.xs.toPx(), barWidth / 2f)
            val barColor = if (muted) colors.border.strong else colors.accent.primary
            for (index in 0 until LEVEL_SCOPE_SAMPLES) {
                val barHeight = dbfsToNormalized(historySampleAt(index)) * height
                if (barHeight > 0f) {
                    val left = index * (barWidth + gap)
                    drawRoundRect(
                        color = barColor,
                        topLeft = Offset(left, height - barHeight),
                        size = Size(barWidth, barHeight),
                        cornerRadius = CornerRadius(corner, corner),
                    )
                }
            }
        }
    }
}

@Composable
private fun ScaleLabels(modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    Layout(
        modifier = modifier,
        content = {
            scaleMarks.forEach { (_, label) ->
                Text(
                    text = label,
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                    maxLines = 1,
                )
            }
        },
    ) { measurables, constraints ->
        val placeables = measurables.map { it.measure(Constraints()) }
        val height = placeables.maxOfOrNull { it.height } ?: 0
        layout(constraints.maxWidth, height) {
            placeables.forEachIndexed { index, placeable ->
                val mark = scaleMarks[index].first
                val raw = (constraints.maxWidth * dbfsToNormalized(mark)).roundToInt()
                val x =
                    when (index) {
                        0 -> 0
                        scaleMarks.lastIndex -> constraints.maxWidth - placeable.width
                        else -> raw - placeable.width / 2
                    }.coerceIn(0, (constraints.maxWidth - placeable.width).coerceAtLeast(0))
                placeable.place(x, 0)
            }
        }
    }
}
