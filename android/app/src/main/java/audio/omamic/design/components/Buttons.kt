package audio.omamic.design.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

enum class ButtonSize {
    DEFAULT,
    LARGE,
}

@Composable
fun PrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    size: ButtonSize = ButtonSize.DEFAULT,
    fillWidth: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    ButtonFrame(
        text = text,
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        size = size,
        fillWidth = fillWidth,
        interactionSource = interactionSource,
        container = if (enabled) colors.accent.primary else colors.bg.surfaceSubtle,
        contentColor =
            if (enabled) {
                colors.accent.onPrimary
            } else {
                colors.fg.primary.copy(alpha = MotionTokens.disabledAlpha)
            },
        focusRingColor = colors.accent.onPrimary,
        borderColor = if (enabled) Color.Transparent else colors.border.subtle,
    )
}

@Composable
fun SecondaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    size: ButtonSize = ButtonSize.DEFAULT,
    fillWidth: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    ButtonFrame(
        text = text,
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        size = size,
        fillWidth = fillWidth,
        interactionSource = interactionSource,
        container = colors.bg.surface,
        contentColor = if (enabled) colors.fg.primary else colors.component.disabledForeground,
        focusRingColor = colors.state.focusRing,
        borderColor = colors.border.default,
    )
}

@Composable
fun GhostButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    size: ButtonSize = ButtonSize.DEFAULT,
    fillWidth: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    ButtonFrame(
        text = text,
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        size = size,
        fillWidth = fillWidth,
        interactionSource = interactionSource,
        container = Color.Transparent,
        contentColor = if (enabled) colors.fg.primary else colors.component.disabledForeground,
        focusRingColor = colors.state.focusRing,
        borderColor = Color.Transparent,
    )
}

@Composable
fun DangerButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    size: ButtonSize = ButtonSize.DEFAULT,
    fillWidth: Boolean = true,
    destructiveConfirm: Boolean = false,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    ButtonFrame(
        text = text,
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        size = size,
        fillWidth = fillWidth,
        interactionSource = interactionSource,
        container =
            if (destructiveConfirm) {
                if (enabled) colors.status.danger
                else colors.status.danger.copy(alpha = MotionTokens.disabledAlpha)
            } else {
                colors.status.dangerSubtle
            },
        contentColor =
            if (destructiveConfirm) {
                if (enabled) colors.status.onDanger
                else colors.status.onDanger.copy(alpha = MotionTokens.disabledAlpha)
            } else {
                if (enabled) colors.status.danger else colors.component.disabledForeground
            },
        focusRingColor = if (destructiveConfirm) colors.status.onDanger else colors.state.focusRing,
        borderColor = Color.Transparent,
    )
}

@Composable
private fun ButtonFrame(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier,
    enabled: Boolean,
    size: ButtonSize,
    fillWidth: Boolean,
    interactionSource: MutableInteractionSource?,
    container: Color,
    contentColor: Color,
    focusRingColor: Color,
    borderColor: Color,
) {
    val colors = LocalThemeColors.current
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val visualHeight =
        if (size == ButtonSize.LARGE) GeometryTokens.size.controlLg
        else GeometryTokens.size.controlMd
    val scale by
        animateFloatAsState(
            targetValue = if (pressed && enabled) MotionTokens.buttonPressedScale else 1f,
            animationSpec =
                tween(durationMillis = MotionTokens.instant, easing = MotionTokens.easing),
            label = "buttonPress",
        )
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    Box(
        modifier =
            (if (fillWidth) modifier.fillMaxWidth() else modifier)
                .heightIn(min = GeometryTokens.size.hitMin)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    enabled = enabled,
                    role = Role.Button,
                    onClick = onClick,
                ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                (if (fillWidth) Modifier.fillMaxWidth() else Modifier)
                    .height(visualHeight)
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                    }
                    .focusRing(focused && enabled, GeometryTokens.radius.md, focusRingColor)
                    .clip(shape)
                    .background(container)
                    .border(GeometryTokens.stroke.hairline, borderColor, shape),
            contentAlignment = Alignment.Center,
        ) {
            if (pressed && enabled) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
            Text(
                text = text,
                style = TypeTokens.action,
                color = contentColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(horizontal = GeometryTokens.space.step4),
            )
        }
    }
}
