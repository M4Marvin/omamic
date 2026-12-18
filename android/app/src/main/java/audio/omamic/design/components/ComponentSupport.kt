package audio.omamic.design.components

import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import audio.omamic.design.tokens.MotionTokens

internal fun Modifier.focusRing(focused: Boolean, radius: Dp, color: Color): Modifier =
    if (!focused) {
        this
    } else {
        drawWithContent {
            drawContent()
            val stroke = MotionTokens.focusRingWidth.toPx()
            val inset = MotionTokens.focusRingOffset.toPx() + stroke / 2f
            val ringWidth = size.width - inset * 2f
            val ringHeight = size.height - inset * 2f
            if (ringWidth > 0f && ringHeight > 0f) {
                val corner = (radius.toPx() - inset).coerceAtLeast(0f)
                drawRoundRect(
                    color = color,
                    topLeft = Offset(inset, inset),
                    size = Size(ringWidth, ringHeight),
                    cornerRadius = CornerRadius(corner, corner),
                    style = Stroke(width = stroke),
                )
            }
        }
    }

internal fun disabledColor(color: Color, enabled: Boolean): Color =
    if (enabled) color else color.copy(alpha = MotionTokens.disabledAlpha)
