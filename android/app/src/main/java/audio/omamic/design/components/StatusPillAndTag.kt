package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.semantics
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

enum class StatusPillTone {
    NEUTRAL,
    POSITIVE,
    WARNING,
    DANGER,
    ACCENT,
}

@Composable
fun StatusPill(
    label: String,
    tone: StatusPillTone,
    modifier: Modifier = Modifier,
    showDot: Boolean = false,
    enabled: Boolean = true,
) {
    val colors = LocalThemeColors.current
    val (foreground, container) =
        when (tone) {
            StatusPillTone.NEUTRAL -> colors.fg.secondary to colors.bg.surfaceSubtle
            StatusPillTone.POSITIVE -> colors.status.positive to colors.status.positiveSubtle
            StatusPillTone.WARNING -> colors.status.warning to colors.status.warningSubtle
            StatusPillTone.DANGER -> colors.status.danger to colors.status.dangerSubtle
            StatusPillTone.ACCENT -> colors.accent.onSubtle to colors.accent.subtle
        }
    val shape = RoundedCornerShape(GeometryTokens.radius.full)
    val contentColor = disabledColor(foreground, enabled)
    val dotColor =
        disabledColor(
            if (tone == StatusPillTone.ACCENT) colors.accent.primary else foreground,
            enabled,
        )
    Row(
        modifier =
            modifier
                .clip(shape)
                .background(
                    if (enabled) container else container.copy(alpha = MotionTokens.disabledAlpha)
                )
                .padding(
                    horizontal = GeometryTokens.space.step2,
                    vertical = GeometryTokens.space.step1,
                )
                .semantics(mergeDescendants = true) {},
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
    ) {
        if (showDot) {
            Box(
                modifier =
                    Modifier.size(GeometryTokens.size.statusDot)
                        .clip(CircleShape)
                        .background(dotColor)
            )
        }
        Text(text = label, style = TypeTokens.monoLabel, color = contentColor)
    }
}

@Composable
fun Tag(text: String, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.xs)
    Box(
        modifier =
            modifier
                .clip(shape)
                .background(
                    if (enabled) colors.bg.surfaceSubtle
                    else colors.bg.surfaceSubtle.copy(alpha = MotionTokens.disabledAlpha)
                )
                .padding(
                    horizontal = GeometryTokens.space.step2,
                    vertical = GeometryTokens.space.step1,
                )
    ) {
        Text(
            text = text,
            style = TypeTokens.monoMicro,
            color = disabledColor(colors.fg.secondary, enabled),
        )
    }
}
