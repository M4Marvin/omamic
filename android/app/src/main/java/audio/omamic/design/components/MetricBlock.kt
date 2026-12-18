package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

@Composable
fun MetricBlock(
    value: String,
    label: String,
    modifier: Modifier = Modifier,
    unit: String? = null,
    recessed: Boolean = false,
    large: Boolean = true,
    enabled: Boolean = true,
) {
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val container = if (recessed) colors.bg.surfaceSubtle else Color.Transparent
    Box(
        modifier =
            modifier
                .clip(shape)
                .background(container)
                .then(if (recessed) Modifier.padding(GeometryTokens.space.step3) else Modifier)
    ) {
        Column(
            modifier =
                Modifier.graphicsLayer { alpha = if (enabled) 1f else MotionTokens.disabledAlpha },
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            Text(
                text = value,
                style = if (large) TypeTokens.monoMetric else TypeTokens.monoValue,
                color = colors.fg.primary,
            )
            Row(
                verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
            ) {
                Text(text = label, style = TypeTokens.monoMicro, color = colors.fg.muted)
                if (!unit.isNullOrBlank()) {
                    Text(text = unit, style = TypeTokens.monoMicro, color = colors.fg.muted)
                }
            }
        }
    }
}
