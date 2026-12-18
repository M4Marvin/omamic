package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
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

@Composable
fun ListRow(
    title: String,
    modifier: Modifier = Modifier,
    subline: String? = null,
    doubleLine: Boolean = false,
    selected: Boolean = false,
    enabled: Boolean = true,
    standalone: Boolean = false,
    onClick: (() -> Unit)? = null,
    interactionSource: MutableInteractionSource? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
    sublineMono: Boolean = false,
) {
    val colors = LocalThemeColors.current
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val interactive = enabled && onClick != null
    val inGroupedList = LocalInGroupedList.current
    val drawStandalone = standalone && !inGroupedList
    val drawSelectedShape = selected && !inGroupedList
    val drawShape = drawStandalone || drawSelectedShape
    val titleColor =
        disabledColor(if (selected) colors.accent.onSubtle else colors.fg.primary, enabled)
    val sublineColor =
        disabledColor(if (selected) colors.accent.onSubtle else colors.fg.secondary, enabled)
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    val container =
        when {
            selected -> disabledColor(colors.component.selectedContainer, enabled)
            drawStandalone -> colors.bg.surface
            else -> Color.Transparent
        }
    val borderColor =
        if (selected) disabledColor(colors.accent.primary, enabled) else colors.border.subtle
    val borderWidth = if (selected) GeometryTokens.stroke.active else GeometryTokens.stroke.hairline
    val clickModifier =
        if (onClick != null) {
            Modifier.clickable(
                interactionSource = source,
                indication = null,
                enabled = interactive,
                role = Role.Button,
                onClick = onClick,
            )
        } else {
            Modifier
        }
    Box(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(
                    min =
                        if (doubleLine) GeometryTokens.size.rowDouble
                        else GeometryTokens.size.rowSingle
                )
                .focusRing(
                    focused && interactive,
                    if (drawShape) GeometryTokens.radius.md else GeometryTokens.radius.sm,
                    colors.state.focusRing,
                )
                .then(if (drawShape) Modifier.clip(shape) else Modifier)
                .background(container)
                .then(if (drawShape) Modifier.border(borderWidth, borderColor, shape) else Modifier)
                .then(clickModifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        CompositionLocalProvider(
            LocalContentColor provides
                disabledColor(if (selected) colors.accent.onSubtle else colors.fg.primary, enabled)
        ) {
            Row(
                modifier =
                    Modifier.fillMaxWidth()
                        .padding(
                            horizontal = GeometryTokens.space.step4,
                            vertical = GeometryTokens.space.step2,
                        )
                        .graphicsLayer { alpha = if (enabled) 1f else MotionTokens.disabledAlpha },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                ) {
                    Text(
                        text = title,
                        style = TypeTokens.heading,
                        color = titleColor,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (!subline.isNullOrBlank()) {
                        Text(
                            text = subline,
                            style = if (sublineMono) TypeTokens.monoLabel else TypeTokens.bodySmall,
                            color = sublineColor,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (trailing != null) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                        content = trailing,
                    )
                }
            }
        }
        if (pressed && interactive) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}
