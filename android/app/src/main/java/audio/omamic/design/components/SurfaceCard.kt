package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.Dp
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens

@Composable
fun SurfaceCard(
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    enabled: Boolean = true,
    cornerRadius: Dp = GeometryTokens.radius.md,
    contentPadding: PaddingValues =
        PaddingValues(
            start = GeometryTokens.space.step4,
            top = GeometryTokens.space.step4,
            end = GeometryTokens.space.step4,
            bottom = GeometryTokens.space.step4,
        ),
    containerColor: Color? = null,
    borderColor: Color? = null,
    borderWidth: Dp? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(cornerRadius)
    val resolvedContainer =
        containerColor ?: if (selected) colors.accent.subtle else colors.bg.surface
    val resolvedBorderColor =
        borderColor ?: if (selected) colors.accent.primary else colors.border.subtle
    val resolvedBorderWidth =
        borderWidth
            ?: if (selected) GeometryTokens.stroke.active else GeometryTokens.stroke.hairline
    Box(
        modifier =
            modifier
                .clip(shape)
                .background(resolvedContainer)
                .border(resolvedBorderWidth, resolvedBorderColor, shape)
    ) {
        Column(
            modifier =
                Modifier.padding(contentPadding).graphicsLayer {
                    alpha = if (enabled) 1f else MotionTokens.disabledAlpha
                },
            content = content,
        )
    }
}
