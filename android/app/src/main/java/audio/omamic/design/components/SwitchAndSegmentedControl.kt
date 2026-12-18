package audio.omamic.design.components

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.components.audio.performDetentHaptic
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

data class SegmentOption<T>(val value: T, val label: String, val enabled: Boolean = true)

@Composable
fun OmamicSwitch(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val trackContainer =
        disabledColor(if (checked) colors.accent.subtle else colors.bg.surfaceSubtle, enabled)
    val trackBorder =
        disabledColor(if (checked) colors.accent.primary else colors.border.default, enabled)
    val borderWidth = if (checked) GeometryTokens.stroke.active else GeometryTokens.stroke.hairline
    val thumbColor =
        disabledColor(if (checked) colors.accent.primary else colors.fg.primary, enabled)
    val shape = RoundedCornerShape(GeometryTokens.radius.full)
    val thumbOffset by
        animateDpAsState(
            targetValue =
                if (checked) {
                    GeometryTokens.size.switchTrackWidth -
                        GeometryTokens.size.switchThumb -
                        GeometryTokens.size.switchThumbInset
                } else {
                    GeometryTokens.size.switchThumbInset
                },
            animationSpec = tween(durationMillis = MotionTokens.fast, easing = MotionTokens.easing),
            label = "switchThumb",
        )
    Box(
        modifier =
            modifier
                .heightIn(min = GeometryTokens.size.hitMin)
                .toggleable(
                    value = checked,
                    enabled = enabled,
                    role = Role.Switch,
                    interactionSource = source,
                    indication = null,
                    onValueChange = { next ->
                        view.performDetentHaptic()
                        onCheckedChange(next)
                    },
                ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.width(GeometryTokens.size.switchTrackWidth)
                    .height(GeometryTokens.size.switchTrackHeight)
                    .focusRing(
                        focused && enabled,
                        GeometryTokens.radius.full,
                        colors.state.focusRing,
                    )
                    .clip(shape)
                    .background(trackContainer)
                    .border(borderWidth, trackBorder, shape)
        ) {
            if (pressed && enabled) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
            Box(
                modifier =
                    Modifier.align(Alignment.CenterStart)
                        .offset(x = thumbOffset)
                        .size(GeometryTokens.size.switchThumb)
                        .clip(CircleShape)
                        .background(thumbColor)
            )
        }
    }
}

@Composable
fun <T> SegmentedControl(
    options: List<SegmentOption<T>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    interactionSources: Map<T, MutableInteractionSource> = emptyMap(),
) {
    val colors = LocalThemeColors.current
    val sources = remember(options) { options.map { MutableInteractionSource() } }
    val trackShape = RoundedCornerShape(GeometryTokens.radius.md)
    val thumbShape = RoundedCornerShape(GeometryTokens.radius.sm)
    Box(
        modifier.fillMaxWidth().height(GeometryTokens.size.hitMin),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.size.controlSm)
                    .clip(trackShape)
                    .background(colors.bg.surfaceSubtle)
                    .border(GeometryTokens.stroke.hairline, colors.border.subtle, trackShape)
        )
        Row(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.size.hitMin)
                    .padding(horizontal = GeometryTokens.space.step1)
                    .selectableGroup(),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            options.forEachIndexed { index, option ->
                val optionEnabled = enabled && option.enabled
                val isSelected = option.value == selected
                val source = interactionSources[option.value] ?: sources[index]
                val pressed by source.collectIsPressedAsState()
                val focused by source.collectIsFocusedAsState()
                val thumbColor =
                    if (isSelected) disabledColor(colors.accent.subtle, optionEnabled)
                    else Color.Transparent
                val thumbBorderColor =
                    if (isSelected) disabledColor(colors.accent.primary, optionEnabled)
                    else Color.Transparent
                val labelColor =
                    when {
                        !optionEnabled -> colors.component.disabledForeground
                        isSelected -> colors.accent.onSubtle
                        else -> colors.fg.secondary
                    }
                Box(
                    modifier =
                        Modifier.weight(1f)
                            .fillMaxHeight()
                            .selectable(
                                selected = isSelected,
                                enabled = optionEnabled,
                                role = Role.RadioButton,
                                interactionSource = source,
                                indication = null,
                                onClick = { onSelect(option.value) },
                            ),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier =
                            Modifier.fillMaxWidth()
                                .height(GeometryTokens.size.controlSm - GeometryTokens.space.step2)
                                .focusRing(
                                    focused && optionEnabled,
                                    GeometryTokens.radius.sm,
                                    colors.state.focusRing,
                                )
                                .clip(thumbShape)
                                .background(thumbColor)
                                .then(
                                    if (isSelected) {
                                        Modifier.border(
                                            GeometryTokens.stroke.active,
                                            thumbBorderColor,
                                            thumbShape,
                                        )
                                    } else {
                                        Modifier
                                    }
                                ),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (pressed && optionEnabled) {
                            Box(Modifier.matchParentSize().background(colors.state.pressed))
                        }
                        Text(
                            text = option.label,
                            style = TypeTokens.action,
                            color = labelColor,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = GeometryTokens.space.step2),
                        )
                    }
                }
            }
        }
    }
}
