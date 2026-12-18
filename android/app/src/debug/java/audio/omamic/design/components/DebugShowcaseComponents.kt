package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

data class TopBarAction(
    val contentDescription: String,
    val onClick: () -> Unit,
    val icon: @Composable () -> Unit,
    val enabled: Boolean = true,
)

@Composable
fun OmamicTopBar(
    title: String,
    modifier: Modifier = Modifier,
    scrolled: Boolean = false,
    actions: List<TopBarAction> = emptyList(),
) {
    require(actions.size <= 2) { "TopBar supports at most 2 trailing actions" }
    val colors = LocalThemeColors.current
    Column(modifier = modifier.fillMaxWidth().background(colors.bg.canvas)) {
        Row(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.size.topBar)
                    .padding(start = GeometryTokens.space.step4),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = title,
                style = TypeTokens.title,
                color = colors.fg.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f).padding(end = GeometryTokens.space.step4),
            )
            actions.forEach { action -> TopBarActionButton(action) }
        }
        if (scrolled) {
            Box(
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.stroke.hairline)
                    .background(colors.border.subtle)
            )
        }
    }
}

@Composable
private fun TopBarActionButton(action: TopBarAction) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    Box(
        modifier =
            Modifier.size(GeometryTokens.size.hitMin)
                .focusRing(
                    focused && action.enabled,
                    GeometryTokens.radius.full,
                    colors.state.focusRing,
                )
                .clip(CircleShape)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    enabled = action.enabled,
                    role = Role.Button,
                    onClick = action.onClick,
                )
                .semantics { contentDescription = action.contentDescription },
        contentAlignment = Alignment.Center,
    ) {
        if (pressed && action.enabled) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
        Box(
            modifier = Modifier.size(GeometryTokens.size.iconLg),
            contentAlignment = Alignment.Center,
        ) {
            CompositionLocalProvider(
                LocalContentColor provides disabledColor(colors.fg.primary, action.enabled)
            ) {
                action.icon()
            }
        }
    }
}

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
                verticalAlignment = Alignment.CenterVertically,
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
