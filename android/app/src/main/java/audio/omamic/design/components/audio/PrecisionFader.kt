package audio.omamic.design.components.audio

import android.view.View
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

internal class FaderModel(
    val minValue: Float,
    val maxValue: Float,
    detentValue: Float?,
    val defaultValue: Float,
    private val detentDeadband: Float = MotionTokens.faderDetentDeadband,
) {
    init {
        require(maxValue > minValue) { "Fader maxValue must exceed minValue" }
    }

    val detentValue: Float? = detentValue?.coerceIn(minValue, maxValue)
    private val range: Float = maxValue - minValue

    fun clamp(value: Float): Float = value.coerceIn(minValue, maxValue)

    fun fractionOf(value: Float): Float = ((clamp(value) - minValue) / range).coerceIn(0f, 1f)

    fun isInDetent(value: Float): Boolean {
        val detent = detentValue ?: return false
        return abs(clamp(value) - detent) <= range * detentDeadband
    }

    fun crossesDetent(previousRaw: Float, nextRaw: Float): Boolean {
        val detent = detentValue ?: return false
        val prev = clamp(previousRaw)
        val next = clamp(nextRaw)
        return prev != next && (prev - detent) * (next - detent) <= 0f
    }

    fun shouldTriggerDetentHaptic(
        previousRaw: Float,
        nextRaw: Float,
        wasInDetent: Boolean,
    ): Boolean = !wasInDetent && (isInDetent(nextRaw) || crossesDetent(previousRaw, nextRaw))

    fun snap(value: Float): Float {
        val clamped = clamp(value)
        val detent = detentValue ?: return clamped
        return if (isInDetent(clamped)) clamp(detent) else clamped
    }

    fun valueAtFraction(fraction: Float): Float = snap(minValue + fraction.coerceIn(0f, 1f) * range)

    fun reset(): Float = snap(defaultValue)
}

private fun updateFaderFromPosition(
    x: Float,
    width: Int,
    density: Density,
    model: FaderModel,
    wasInDetent: BooleanArray,
    lastRawValue: FloatArray,
    hapticsEnabled: Boolean,
    view: View,
    onValueChange: (Float) -> Unit,
) {
    val thumbHalf = with(density) { GeometryTokens.size.faderThumbWidth.toPx() } / 2f
    val usable = (width - thumbHalf * 2f).coerceAtLeast(1f)
    val fraction = ((x - thumbHalf) / usable).coerceIn(0f, 1f)
    val raw = model.minValue + fraction * (model.maxValue - model.minValue)
    val inside = model.isInDetent(raw)
    if (model.shouldTriggerDetentHaptic(lastRawValue[0], raw, wasInDetent[0]) && hapticsEnabled) {
        view.performDetentHaptic()
    }
    wasInDetent[0] = inside
    lastRawValue[0] = raw
    onValueChange(model.valueAtFraction(fraction))
}

@Composable
fun PrecisionFader(
    label: String,
    value: Float,
    onValueChange: (Float) -> Unit,
    valueFormatter: (Float) -> String,
    minValue: Float,
    maxValue: Float,
    defaultValue: Float,
    modifier: Modifier = Modifier,
    detentValue: Float? = null,
    bipolar: Boolean = false,
    enabled: Boolean = true,
    hapticsEnabled: Boolean = true,
    onValueChangeFinished: (() -> Unit)? = null,
    interactionSource: MutableInteractionSource? = null,
    fillColor: Color? = null,
    labelStyle: TextStyle? = null,
    labelColor: Color? = null,
    showValue: Boolean = true,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val model =
        remember(minValue, maxValue, detentValue, defaultValue) {
            FaderModel(
                minValue = minValue,
                maxValue = maxValue,
                detentValue = detentValue,
                defaultValue = defaultValue,
                detentDeadband = MotionTokens.faderDetentDeadband,
            )
        }
    val displayValue = model.clamp(value)
    val formattedValue = valueFormatter(displayValue)
    val currentDisplayValue = rememberUpdatedState(displayValue)
    val currentOnValueChange = rememberUpdatedState(onValueChange)
    val currentOnFinished = rememberUpdatedState(onValueChangeFinished)
    val currentHaptics = rememberUpdatedState(hapticsEnabled)
    val wasInDetent = remember(model) { booleanArrayOf(model.isInDetent(displayValue)) }
    val lastRawValue = remember(model) { floatArrayOf(displayValue) }
    val interactionModifier =
        if (enabled) {
            Modifier.pointerInput(model) {
                    detectTapGestures(
                        onDoubleTap = {
                            val reset = model.reset()
                            wasInDetent[0] = model.isInDetent(reset)
                            lastRawValue[0] = reset
                            currentOnValueChange.value(reset)
                            if (currentHaptics.value) view.performDetentHaptic()
                            currentOnFinished.value?.invoke()
                        },
                        onTap = { position ->
                            wasInDetent[0] = model.isInDetent(currentDisplayValue.value)
                            lastRawValue[0] = currentDisplayValue.value
                            updateFaderFromPosition(
                                x = position.x,
                                width = size.width,
                                density = this,
                                model = model,
                                wasInDetent = wasInDetent,
                                lastRawValue = lastRawValue,
                                hapticsEnabled = currentHaptics.value,
                                view = view,
                                onValueChange = { currentOnValueChange.value(it) },
                            )
                            currentOnFinished.value?.invoke()
                        },
                    )
                }
                .pointerInput(model) {
                    detectHorizontalDragGestures(
                        onDragStart = { offset ->
                            wasInDetent[0] = model.isInDetent(currentDisplayValue.value)
                            lastRawValue[0] = currentDisplayValue.value
                            updateFaderFromPosition(
                                x = offset.x,
                                width = size.width,
                                density = this,
                                model = model,
                                wasInDetent = wasInDetent,
                                lastRawValue = lastRawValue,
                                hapticsEnabled = currentHaptics.value,
                                view = view,
                                onValueChange = { currentOnValueChange.value(it) },
                            )
                        },
                        onHorizontalDrag = { change, _ ->
                            change.consume()
                            updateFaderFromPosition(
                                x = change.position.x,
                                width = size.width,
                                density = this,
                                model = model,
                                wasInDetent = wasInDetent,
                                lastRawValue = lastRawValue,
                                hapticsEnabled = currentHaptics.value,
                                view = view,
                                onValueChange = { currentOnValueChange.value(it) },
                            )
                        },
                        onDragEnd = { currentOnFinished.value?.invoke() },
                        onDragCancel = { currentOnFinished.value?.invoke() },
                    )
                }
                .focusable(enabled = true, interactionSource = source)
        } else {
            Modifier
        }
    val semanticsModifier =
        Modifier.semantics {
            contentDescription = label
            stateDescription = formattedValue
            progressBarRangeInfo = ProgressBarRangeInfo(displayValue, minValue..maxValue)
            if (enabled) {
                setProgress { target ->
                    val snapped = model.snap(target)
                    val previousInDetent = model.isInDetent(currentDisplayValue.value)
                    val landsInDetent = model.isInDetent(snapped)
                    if (landsInDetent && !previousInDetent && currentHaptics.value) {
                        view.performDetentHaptic()
                    }
                    wasInDetent[0] = landsInDetent
                    lastRawValue[0] = snapped
                    currentOnValueChange.value(snapped)
                    currentOnFinished.value?.invoke()
                    true
                }
            }
        }
    Column(
        modifier =
            modifier.fillMaxWidth().graphicsLayer {
                alpha = if (enabled) 1f else MotionTokens.disabledAlpha
            },
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                style = labelStyle ?: TypeTokens.heading,
                color = labelColor ?: colors.fg.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier =
                    Modifier.then(
                            if (showValue) Modifier.padding(end = GeometryTokens.space.step3)
                            else Modifier
                        )
                        .weight(1f),
            )
            if (showValue) {
                Text(
                    text = formattedValue,
                    style = TypeTokens.monoValue,
                    color = colors.fg.primary,
                    maxLines = 1,
                )
            }
        }
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.size.hitMin)
                    .then(interactionModifier)
                    .then(semanticsModifier)
        ) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val thumbWidth = GeometryTokens.size.faderThumbWidth.toPx()
                val thumbHeight = GeometryTokens.size.faderThumbHeight.toPx()
                val trackHeight = GeometryTokens.size.faderTrackHeight.toPx()
                val centerY = size.height / 2f
                val railLeft = thumbWidth / 2f
                val railRight = (size.width - thumbWidth / 2f).coerceAtLeast(railLeft)
                val railWidth = railRight - railLeft
                if (railWidth <= 0f) return@Canvas
                val railTop = centerY - trackHeight / 2f
                val railRadius = GeometryTokens.radius.xs.toPx()
                val railCorner = CornerRadius(railRadius, railRadius)
                drawRoundRect(
                    color = colors.component.sliderTrack,
                    topLeft = Offset(railLeft, railTop),
                    size = Size(railWidth, trackHeight),
                    cornerRadius = railCorner,
                )
                drawRoundRect(
                    color = colors.border.default,
                    topLeft = Offset(railLeft, railTop),
                    size = Size(railWidth, trackHeight),
                    cornerRadius = railCorner,
                    style = Stroke(width = GeometryTokens.stroke.hairline.toPx()),
                )
                val currentFraction = model.fractionOf(displayValue)
                val anchorFraction =
                    when {
                        !bipolar -> 0f
                        model.detentValue != null -> model.fractionOf(model.detentValue)
                        else -> 0.5f
                    }
                val anchorX = railLeft + railWidth * anchorFraction
                val currentX = railLeft + railWidth * currentFraction
                val fillLeft = min(anchorX, currentX)
                val fillRight = max(anchorX, currentX)
                if (fillRight > fillLeft) {
                    drawRoundRect(
                        color = fillColor ?: colors.component.sliderActive,
                        topLeft = Offset(fillLeft, railTop),
                        size = Size(fillRight - fillLeft, trackHeight),
                        cornerRadius = railCorner,
                    )
                }
                val detentFraction = model.detentValue?.let { model.fractionOf(it) }
                val tickHeight = GeometryTokens.size.faderTickHeight.toPx()
                val detentTickHeight = GeometryTokens.size.faderDetentTickHeight.toPx()
                val tickStroke = GeometryTokens.stroke.hairline.toPx()
                fun drawTick(fraction: Float, height: Float) {
                    val x = railLeft + railWidth * fraction
                    drawLine(
                        color = colors.border.default,
                        start = Offset(x, centerY - height / 2f),
                        end = Offset(x, centerY + height / 2f),
                        strokeWidth = tickStroke,
                    )
                }
                for (index in 0..4) {
                    val fraction = index / 4f
                    val isDetent = detentFraction != null && abs(fraction - detentFraction) < 0.001f
                    drawTick(fraction, if (isDetent) detentTickHeight else tickHeight)
                }
                if (
                    detentFraction != null && (0..4).none { abs(it / 4f - detentFraction) < 0.001f }
                ) {
                    drawTick(detentFraction, detentTickHeight)
                }
                val thumbCenterX = railLeft + railWidth * currentFraction
                val thumbLeft = thumbCenterX - thumbWidth / 2f
                val thumbTop = centerY - thumbHeight / 2f
                val thumbRadius = GeometryTokens.radius.xs.toPx()
                drawRoundRect(
                    color = colors.fg.primary,
                    topLeft = Offset(thumbLeft, thumbTop),
                    size = Size(thumbWidth, thumbHeight),
                    cornerRadius = CornerRadius(thumbRadius, thumbRadius),
                )
                if (focused && enabled) {
                    val ringStroke = MotionTokens.focusRingWidth.toPx()
                    val ringInset = MotionTokens.focusRingOffset.toPx() + ringStroke / 2f
                    val ringRadius = (thumbRadius - ringInset).coerceAtLeast(0f)
                    drawRoundRect(
                        color = colors.bg.surface,
                        topLeft = Offset(thumbLeft + ringInset, thumbTop + ringInset),
                        size =
                            Size(
                                (thumbWidth - ringInset * 2f).coerceAtLeast(0f),
                                (thumbHeight - ringInset * 2f).coerceAtLeast(0f),
                            ),
                        cornerRadius = CornerRadius(ringRadius, ringRadius),
                        style = Stroke(width = ringStroke),
                    )
                }
            }
        }
    }
}
