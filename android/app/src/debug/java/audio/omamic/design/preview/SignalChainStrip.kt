package audio.omamic.design.preview

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.components.focusRing
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens

enum class SignalChainNodeState {
    ACTIVE,
    BYPASSED,
    WARNING,
}

data class SignalChainNode(
    val code: String,
    val value: String,
    val state: SignalChainNodeState,
    val onClick: () -> Unit,
    val enabled: Boolean = true,
)

@Composable
fun SignalChainStrip(nodes: List<SignalChainNode>, modifier: Modifier = Modifier) {
    Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        nodes.forEachIndexed { index, node ->
            SignalChainNodeView(node = node, modifier = Modifier.weight(1f))
            if (index < nodes.lastIndex) {
                val next = nodes[index + 1]
                val live =
                    node.enabled &&
                        next.enabled &&
                        node.state != SignalChainNodeState.BYPASSED &&
                        next.state != SignalChainNodeState.BYPASSED
                SignalLink(
                    live = live,
                    modifier =
                        Modifier.width(GeometryTokens.size.signalLinkWidth)
                            .height(GeometryTokens.size.hitMin),
                )
            }
        }
    }
}

@Composable
private fun SignalChainNodeView(node: SignalChainNode, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val container: Color =
        when (node.state) {
            SignalChainNodeState.ACTIVE -> colors.accent.subtle
            SignalChainNodeState.BYPASSED -> colors.bg.surfaceSubtle
            SignalChainNodeState.WARNING -> colors.status.warningSubtle
        }
    val borderColor: Color =
        when (node.state) {
            SignalChainNodeState.ACTIVE -> colors.accent.primary
            SignalChainNodeState.BYPASSED -> colors.border.subtle
            SignalChainNodeState.WARNING -> colors.status.warning
        }
    val contentColor: Color =
        when (node.state) {
            SignalChainNodeState.ACTIVE -> colors.accent.onSubtle
            SignalChainNodeState.BYPASSED -> colors.fg.muted
            SignalChainNodeState.WARNING -> colors.status.warning
        }
    val borderWidth =
        if (node.state == SignalChainNodeState.ACTIVE) GeometryTokens.stroke.active
        else GeometryTokens.stroke.hairline
    Box(
        modifier =
            modifier
                .heightIn(min = GeometryTokens.size.hitMin)
                .graphicsLayer { alpha = if (node.enabled) 1f else MotionTokens.disabledAlpha }
                .focusRing(
                    focused && node.enabled,
                    GeometryTokens.radius.sm,
                    colors.state.focusRing,
                )
                .clip(shape)
                .background(container)
                .border(borderWidth, borderColor, shape)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    enabled = node.enabled,
                    role = Role.Button,
                    onClick = node.onClick,
                )
                .semantics(mergeDescendants = true) {},
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .padding(
                        horizontal = GeometryTokens.space.step2,
                        vertical = GeometryTokens.space.step1,
                    ),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = node.code,
                style = TypeTokens.monoMicro,
                color = contentColor,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = node.value,
                style = TypeTokens.monoLabel,
                color = contentColor,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (pressed && node.enabled) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

@Composable
private fun SignalLink(live: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val lineColor = if (live) colors.accent.primary else colors.border.default
    Canvas(modifier = modifier) {
        val stroke = GeometryTokens.stroke.hairline.toPx()
        val arrow = GeometryTokens.size.signalArrowSize.toPx()
        val centerY = size.height / 2f
        val tipX = (size.width - stroke / 2f).coerceAtLeast(0f)
        val headStart = (tipX - arrow).coerceAtLeast(0f)
        drawLine(
            color = lineColor,
            start = Offset(0f, centerY),
            end = Offset(tipX, centerY),
            strokeWidth = stroke,
        )
        drawLine(
            color = lineColor,
            start = Offset(headStart, centerY - arrow),
            end = Offset(tipX, centerY),
            strokeWidth = stroke,
        )
        drawLine(
            color = lineColor,
            start = Offset(headStart, centerY + arrow),
            end = Offset(tipX, centerY),
            strokeWidth = stroke,
        )
    }
}
