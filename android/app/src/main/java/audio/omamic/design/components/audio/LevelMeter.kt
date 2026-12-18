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
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import audio.omamic.R
import audio.omamic.design.components.focusRing
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import kotlin.math.ceil
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.roundToInt

const val METER_MIN_DBFS: Float = -48f
const val METER_MAX_DBFS: Float = 0f
const val LEVEL_SCOPE_SAMPLES: Int = 96

private const val SEGMENT_COUNT = 48
private const val HOT_ZONE_DB = -6f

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
    private val attackMillis: Float = MotionTokens.meterAttackMillis,
    private val releaseMillis: Float = MotionTokens.meterReleaseMillis,
) {
    var levelDbfs: Float = METER_MIN_DBFS
        private set

    var peakDbfs: Float = METER_MIN_DBFS
        private set

    var clipLatched: Boolean = false
        private set

    private var lastUpdateNanos: Long? = null
    private var holdUntilNanos: Long = 0L
    private var clipArmed: Boolean = true
    private val holdNanos: Long = holdMillis * 1_000_000L

    fun update(rawDbfs: Float?, nowMillis: Long) {
        updateNanos(rawDbfs, nowMillis * 1_000_000L)
    }

    fun updateNanos(rawDbfs: Float?, nowNanos: Long) {
        if (rawDbfs == null) {
            reset()
            return
        }
        val level = clampDb(rawDbfs)
        val previousNanos = lastUpdateNanos
        if (previousNanos == null || nowNanos < previousNanos) {
            levelDbfs = level
            peakDbfs = level
            holdUntilNanos = nowNanos + holdNanos
        } else {
            val dtMs = (nowNanos - previousNanos) / 1_000_000f
            if (dtMs > 0f) {
                val tauMs = if (level >= levelDbfs) attackMillis else releaseMillis
                val alpha = if (tauMs <= 0f) 1f else 1f - exp(-dtMs / tauMs)
                levelDbfs = clampDb(levelDbfs + (level - levelDbfs) * alpha)
            }
            if (level >= peakDbfs) {
                peakDbfs = level
                holdUntilNanos = nowNanos + holdNanos
            } else {
                val decayStartNanos = maxOf(previousNanos, holdUntilNanos)
                if (nowNanos > decayStartNanos) {
                    val decayed =
                        peakDbfs -
                            decayDbPerSecond * ((nowNanos - decayStartNanos) / 1_000_000_000f)
                    if (level >= decayed) {
                        peakDbfs = level
                        holdUntilNanos = nowNanos + holdNanos
                    } else {
                        peakDbfs = decayed
                    }
                }
            }
        }
        lastUpdateNanos = nowNanos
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
        levelDbfs = METER_MIN_DBFS
        peakDbfs = METER_MIN_DBFS
        clipLatched = false
        clipArmed = true
        lastUpdateNanos = null
        holdUntilNanos = 0L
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
    val clipClearLabel = stringResource(R.string.clip_desc)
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
                    Modifier.defaultMinSize(minHeight = GeometryTokens.size.hitMin)
                        .semantics { contentDescription = clipClearLabel }
                        .clickable(
                            interactionSource = interactionSource,
                            indication = null,
                            role = Role.Button,
                            onClickLabel = clipClearLabel,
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
        if (showClipBadge) {
            Row(
                modifier = Modifier.fillMaxWidth().height(GeometryTokens.size.patchPillHeight),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier =
                        Modifier.defaultMinSize(
                            minWidth = GeometryTokens.size.clipSlotWidth,
                            minHeight = GeometryTokens.size.patchPillHeight,
                        ),
                    contentAlignment = Alignment.CenterEnd,
                ) {
                    if (clipLatched) {
                        Box(
                            modifier =
                                Modifier.clip(RoundedCornerShape(GeometryTokens.radius.xs))
                                    .background(colors.status.dangerSubtle)
                                    .padding(
                                        horizontal = GeometryTokens.space.step2,
                                        vertical = GeometryTokens.space.step1,
                                    ),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = stringResource(R.string.console_clip),
                                style = TypeTokens.monoMicro,
                                color = colors.status.danger,
                                maxLines = 1,
                            )
                        }
                    }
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
                fun zoneColor(index: Int): Color {
                    if (muted) return colors.border.strong
                    val segmentTopDb =
                        METER_MIN_DBFS +
                            (METER_MAX_DBFS - METER_MIN_DBFS) * (index + 1) / SEGMENT_COUNT
                    return when {
                        segmentTopDb >= MotionTokens.meterClipThresholdDb -> colors.status.danger
                        segmentTopDb >= HOT_ZONE_DB -> colors.status.warning
                        else -> colors.audio.live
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
    showScaleLabels: Boolean = true,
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
        Row(
            modifier =
                Modifier.fillMaxSize()
                    .padding(
                        horizontal = GeometryTokens.space.step1,
                        vertical = GeometryTokens.space.step2,
                    ),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            if (showScaleLabels) {
                ScopeScaleLabels(
                    modifier = Modifier.width(GeometryTokens.size.meterScaleWidth).fillMaxHeight()
                )
            }
            Canvas(modifier = Modifier.weight(1f).fillMaxHeight()) {
                historyVersion()
                val width = size.width
                val height = size.height
                if (width <= 0f || height <= 0f) return@Canvas
                val hairline = GeometryTokens.stroke.hairline.toPx()
                val referenceColor = colors.border.default
                for (db in listOf(0f, -6f, -12f, -24f, -48f)) {
                    val y =
                        (height * (1f - dbfsToNormalized(db))).coerceIn(
                            hairline / 2f,
                            height - hairline / 2f,
                        )
                    drawLine(
                        color = referenceColor,
                        start = Offset(0f, y),
                        end = Offset(width, y),
                        strokeWidth = hairline,
                    )
                }
                if (muted) {
                    val activeStroke = GeometryTokens.stroke.active.toPx()
                    val datumY = (height - activeStroke / 2f).coerceAtLeast(0f)
                    drawLine(
                        color = colors.status.danger,
                        start = Offset(0f, datumY),
                        end = Offset(width, datumY),
                        strokeWidth = activeStroke,
                    )
                } else {
                    val gap = GeometryTokens.size.meterSegmentGap.toPx()
                    val barWidth = (width - gap * (LEVEL_SCOPE_SAMPLES - 1)) / LEVEL_SCOPE_SAMPLES
                    if (barWidth <= 0f) return@Canvas
                    val corner = minOf(GeometryTokens.radius.xs.toPx(), barWidth / 2f)
                    for (index in 0 until LEVEL_SCOPE_SAMPLES) {
                        val sampleDb = historySampleAt(index)
                        val barHeight = dbfsToNormalized(sampleDb) * height
                        if (barHeight > 0f) {
                            val left = index * (barWidth + gap)
                            val barColor =
                                when {
                                    sampleDb >= MotionTokens.meterClipThresholdDb ->
                                        colors.status.danger
                                    sampleDb >= HOT_ZONE_DB -> colors.status.warning
                                    else -> colors.audio.live
                                }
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
    }
}

private val fullScopeScaleMarks =
    listOf(0f to "0", HOT_ZONE_DB to "-6", -12f to "-12", -24f to "-24")
private val mediumScopeScaleMarks = listOf(0f to "0", -12f to "-12", -24f to "-24")
private val compactScopeScaleMarks = listOf(0f to "0", -24f to "-24")
private val minimalScopeScaleMarks = listOf(0f to "0")

internal fun selectScopeScaleMarks(
    availableHeightPx: Int,
    labelHeightPx: Int,
    minGapPx: Int,
): List<Pair<Float, String>> {
    if (availableHeightPx <= 0 || labelHeightPx <= 0 || availableHeightPx < labelHeightPx) {
        return emptyList()
    }
    val safeGap = minGapPx.coerceAtLeast(0)
    val requiredSpacing = labelHeightPx + safeGap

    fun fits(marks: List<Pair<Float, String>>): Boolean {
        val requiredTotalHeight = labelHeightPx * marks.size + safeGap * (marks.size - 1)
        if (availableHeightPx < requiredTotalHeight) return false
        for (index in 0 until marks.lastIndex) {
            val upperY = availableHeightPx * (1f - dbfsToNormalized(marks[index].first))
            val lowerY = availableHeightPx * (1f - dbfsToNormalized(marks[index + 1].first))
            if (lowerY - upperY < requiredSpacing) return false
        }
        return true
    }

    return when {
        fits(fullScopeScaleMarks) -> fullScopeScaleMarks
        fits(mediumScopeScaleMarks) -> mediumScopeScaleMarks
        fits(compactScopeScaleMarks) -> compactScopeScaleMarks
        else -> minimalScopeScaleMarks
    }
}

@Composable
private fun ScopeScaleLabels(modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val minGapDp = GeometryTokens.size.meterScaleMinGap
    SubcomposeLayout(modifier = modifier) { constraints ->
        val width = constraints.maxWidth
        val height = if (constraints.hasBoundedHeight) constraints.maxHeight else 0
        if (height <= 0 || width <= 0) {
            return@SubcomposeLayout layout(width.coerceAtLeast(0), height.coerceAtLeast(0)) {}
        }
        val samplePlaceable =
            subcompose("probe") {
                    Text(
                        text = fullScopeScaleMarks.first().second,
                        style = TypeTokens.monoMicro,
                        color = colors.fg.muted,
                        maxLines = 1,
                    )
                }
                .first()
                .measure(Constraints())
        val labelHeightPx = samplePlaceable.height
        val minGapPx = minGapDp.roundToPx()
        val selectedMarks = selectScopeScaleMarks(height, labelHeightPx, minGapPx)
        val placeables =
            if (selectedMarks.isEmpty()) {
                emptyList()
            } else {
                subcompose("labels") {
                        selectedMarks.forEach { (_, label) ->
                            Text(
                                text = label,
                                style = TypeTokens.monoMicro,
                                color = colors.fg.muted,
                                maxLines = 1,
                            )
                        }
                    }
                    .map { it.measure(Constraints()) }
            }
        layout(width, height) {
            if (placeables.isEmpty()) return@layout
            var minY = 0
            placeables.forEachIndexed { index, placeable ->
                val remainingAfter =
                    (index + 1 until placeables.size).sumOf { placeables[it].height + minGapPx }
                val maxAllowedY = (height - placeable.height - remainingAfter).coerceAtLeast(minY)
                val idealY =
                    if (index == 0) {
                        0
                    } else {
                        val mark = selectedMarks[index].first
                        (height * (1f - dbfsToNormalized(mark)) - placeable.height / 2f)
                            .roundToInt()
                    }
                val y =
                    idealY
                        .coerceIn(minY, maxAllowedY)
                        .coerceAtMost((height - placeable.height).coerceAtLeast(0))
                val x = (width - placeable.width).coerceAtLeast(0)
                placeable.place(x, y)
                minY = y + placeable.height + minGapPx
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
