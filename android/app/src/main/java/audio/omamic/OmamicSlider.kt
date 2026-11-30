package audio.omamic

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalDragOrCancellation
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlin.math.abs

/**
 * The precision slider: a thin 4 dp track, a small solid thumb, a 48 dp touch target.
 * `bipolar` fills from the centre outwards with a gentle snap at zero, for gains that
 * mean ±. `level` draws the live input under the value, for the threshold meter.
 */
@Composable
internal fun OmamicSlider(
    value: Float,
    onValueChange: (Float) -> Unit,
    valueRange: ClosedFloatingPointRange<Float>,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    bipolar: Boolean = false,
    center: Float? = null,
    level: (() -> Float)? = null,
    onFinished: (() -> Unit)? = null,
    contentDescription: String? = null,
) {
    val colors = MaterialTheme.colorScheme
    val omamic = LocalOmamicColors.current
    val haptics = LocalHapticFeedback.current
    val range = valueRange.endInclusive - valueRange.start
    val insetPx = with(androidx.compose.ui.platform.LocalDensity.current) { 8.dp.toPx() }
    // The last sent value, so the zero detent can feel the crossing.
    val last = remember(valueRange, bipolar) { mutableFloatStateOf(value) }
    fun update(x: Float, width: Float) {
        val fraction = ((x - insetPx) / (width - insetPx * 2)).coerceIn(0f, 1f)
        var next = valueRange.start + fraction * range
        val detent = when {
            bipolar -> 0f
            center != null -> center
            else -> null
        }
        if (detent != null) {
            val crossed =
                (last.floatValue < detent && next >= detent) ||
                    (last.floatValue > detent && next <= detent)
            val atDetent = abs(next - detent) < (if (bipolar) 0.5f else range * 0.02f)
            if (crossed || (atDetent && last.floatValue != detent))
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
            if (bipolar && abs(next) < 0.5f) next = 0f
        }
        last.floatValue = next
        onValueChange(next)
    }
    Box(
        modifier
            .fillMaxWidth()
            .height(48.dp)
            .then(if (enabled) Modifier else Modifier.alpha(0.38f))
            .then(
                if (!enabled)
                    Modifier
                else
                    Modifier.pointerInput(valueRange, bipolar, center) {
                        awaitEachGesture {
                            val down = awaitFirstDown()
                            update(down.position.x, size.width.toFloat())
                            while (true) {
                                val sloped =
                                    awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ ->
                                        update(change.position.x, size.width.toFloat())
                                    } ?: break
                                var dragged = sloped
                                while (true) {
                                    val change =
                                        awaitHorizontalDragOrCancellation(dragged.id)
                                            ?: break
                                    update(change.position.x, size.width.toFloat())
                                    dragged = change
                                }
                                break
                            }
                            onFinished?.invoke()
                        }
                    },
            )
            .then(
                if (contentDescription != null)
                    Modifier.semantics { this.contentDescription = contentDescription }
                else Modifier,
            ),
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val inset = 8.dp.toPx() / 2f
            val trackWidth = size.width - inset * 2
            val y = size.height / 2f
            val start = Offset(inset, y)
            val end = Offset(inset + trackWidth, y)
            fun xOf(v: Float) = inset + ((v - valueRange.start) / range).coerceIn(0f, 1f) * trackWidth
            val valueX = xOf(value)
            // The resting track, rounded ends.
            drawLine(omamic.border, start, end, 4.dp.toPx(), cap = StrokeCap.Round)
            // The live level, under the value: open past it, closed before it.
            if (level != null) {
                val levelX = xOf(level())
                val reached = level() >= value
                if (levelX > inset)
                    drawLine(
                        if (reached) colors.primary else colors.onSurfaceVariant.copy(alpha = 0.38f),
                        start,
                        Offset(levelX, y),
                        4.dp.toPx(),
                        cap = StrokeCap.Round,
                    )
            }
            // The active fill, from the edge or from the centre outwards.
            val activeFrom = if (bipolar) xOf(0f) else inset
            if (abs(valueX - activeFrom) > 1f)
                drawLine(
                    colors.secondary,
                    Offset(minOf(activeFrom, valueX), y),
                    Offset(maxOf(activeFrom, valueX), y),
                    4.dp.toPx(),
                    cap = StrokeCap.Round,
                )
            // The thumb: a solid 16 dp circle with a base-coloured edge.
            val radius = 8.dp.toPx()
            drawCircle(colors.background, radius = radius, center = Offset(valueX, y))
            drawCircle(
                colors.onSurface,
                radius = radius - 2.dp.toPx(),
                center = Offset(valueX, y),
            )
            // The detent tick, drawn over the thumb so it survives the thumb resting
            // on it: the 0 dB centre, or the 100% no-boost mark.
            if (bipolar || center != null) {
                val detentX = if (bipolar) xOf(0f) else xOf(center ?: 0f)
                drawLine(
                    colors.outlineVariant,
                    Offset(detentX, y - 5.dp.toPx()),
                    Offset(detentX, y + 5.dp.toPx()),
                    2.dp.toPx(),
                )
            }
        }
    }
}
