package audio.omamic.design.preview

import android.view.HapticFeedbackConstants
import android.view.View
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
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.design.components.focusRing
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import java.util.Locale

private fun View.performTransportHaptic() {
    performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
}

enum class TransportPadState {
    IDLE,
    CONNECTING,
    RECONNECTING,
    LIVE,
    MUTED,
}

internal fun formatElapsedSeconds(elapsedSeconds: Long): String {
    val safe = elapsedSeconds.coerceAtLeast(0L)
    val hours = safe / 3600L
    val minutes = (safe % 3600L) / 60L
    val seconds = safe % 60L
    return String.format(Locale.US, "%02d:%02d:%02d", hours, minutes, seconds)
}

@Composable
fun ConsoleTransportPad(
    state: TransportPadState,
    onMainClick: () -> Unit,
    modifier: Modifier = Modifier,
    idleLabel: String = "Start Mic",
    companionLabel: String? = null,
    onCompanionClick: () -> Unit = {},
    companionEnabled: Boolean = true,
    elapsedSeconds: Long = 0L,
    enabled: Boolean = true,
    hapticsEnabled: Boolean = true,
    mainIcon: (@Composable () -> Unit)? = null,
) {
    val view = LocalView.current
    val mainWeight = if (companionLabel != null) 7f else 1f
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TransportMainPad(
            state = state,
            idleLabel = idleLabel,
            elapsedSeconds = elapsedSeconds,
            enabled = enabled,
            mainIcon = mainIcon,
            modifier = Modifier.weight(mainWeight),
            onClick = {
                if (hapticsEnabled) view.performTransportHaptic()
                onMainClick()
            },
        )
        if (companionLabel != null) {
            TransportCompanionPad(
                label = companionLabel,
                enabled = enabled && companionEnabled,
                modifier = Modifier.weight(3f),
                onClick = {
                    if (hapticsEnabled) view.performTransportHaptic()
                    onCompanionClick()
                },
            )
        }
    }
}

@Composable
private fun TransportMainPad(
    state: TransportPadState,
    idleLabel: String,
    elapsedSeconds: Long,
    enabled: Boolean,
    mainIcon: (@Composable () -> Unit)?,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val clickable =
        enabled &&
            (state == TransportPadState.IDLE ||
                state == TransportPadState.LIVE ||
                state == TransportPadState.MUTED)
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    val container: Color =
        when (state) {
            TransportPadState.IDLE,
            TransportPadState.LIVE -> colors.accent.primary
            TransportPadState.CONNECTING,
            TransportPadState.RECONNECTING -> colors.bg.surfaceElevated
            TransportPadState.MUTED -> colors.bg.surfaceSubtle
        }
    val content: Color =
        when (state) {
            TransportPadState.IDLE,
            TransportPadState.LIVE -> colors.accent.onPrimary
            TransportPadState.CONNECTING,
            TransportPadState.RECONNECTING -> colors.fg.primary
            TransportPadState.MUTED -> colors.status.danger
        }
    val borderColor: Color =
        when (state) {
            TransportPadState.CONNECTING,
            TransportPadState.RECONNECTING -> colors.border.strong
            TransportPadState.MUTED -> colors.status.danger
            else -> Color.Transparent
        }
    val borderWidth =
        if (state == TransportPadState.MUTED) GeometryTokens.stroke.active
        else GeometryTokens.stroke.hairline
    val focusRingColor: Color =
        when (state) {
            TransportPadState.IDLE,
            TransportPadState.LIVE -> colors.accent.onPrimary
            else -> colors.state.focusRing
        }
    val clickModifier =
        if (clickable) {
            Modifier.clickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
        } else {
            Modifier
        }
    Box(
        modifier =
            modifier
                .height(GeometryTokens.size.transportPadHeight)
                .graphicsLayer { alpha = if (enabled) 1f else MotionTokens.disabledAlpha }
                .focusRing(focused && clickable, GeometryTokens.radius.md, focusRingColor)
                .clip(shape)
                .background(container)
                .border(borderWidth, borderColor, shape)
                .then(clickModifier),
        contentAlignment = Alignment.Center,
    ) {
        CompositionLocalProvider(LocalContentColor provides content) {
            when (state) {
                TransportPadState.IDLE -> {
                    Row(
                        modifier =
                            Modifier.fillMaxWidth()
                                .padding(horizontal = GeometryTokens.space.step3),
                        horizontalArrangement =
                            Arrangement.spacedBy(
                                GeometryTokens.space.step2,
                                Alignment.CenterHorizontally,
                            ),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        mainIcon?.invoke()
                        Text(
                            text = idleLabel,
                            style = TypeTokens.action,
                            color = content,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                TransportPadState.CONNECTING,
                TransportPadState.RECONNECTING -> {
                    Text(
                        text =
                            if (state == TransportPadState.CONNECTING) "CONNECTING"
                            else "RECONNECTING",
                        style = TypeTokens.monoLabel,
                        color = content,
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = GeometryTokens.space.step3),
                    )
                }
                TransportPadState.LIVE,
                TransportPadState.MUTED -> {
                    Column(
                        modifier =
                            Modifier.fillMaxWidth()
                                .padding(horizontal = GeometryTokens.space.step3),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (state == TransportPadState.LIVE) "LIVE" else "MUTED",
                                style = TypeTokens.title,
                                color = content,
                                maxLines = 1,
                            )
                            Text(
                                text = formatElapsedSeconds(elapsedSeconds),
                                style = TypeTokens.monoValue,
                                color =
                                    if (state == TransportPadState.LIVE) colors.accent.onPrimary
                                    else colors.fg.muted,
                                maxLines = 1,
                            )
                        }
                        Text(
                            text =
                                if (state == TransportPadState.LIVE) "Tap to mute"
                                else "Tap to unmute",
                            style = TypeTokens.bodySmall,
                            color =
                                if (state == TransportPadState.LIVE) colors.accent.onPrimary
                                else colors.fg.secondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
        if (pressed && clickable) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

@Composable
private fun TransportCompanionPad(
    label: String,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    val clickModifier =
        if (enabled) {
            Modifier.clickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
        } else {
            Modifier
        }
    Box(
        modifier =
            modifier
                .height(GeometryTokens.size.transportPadHeight)
                .graphicsLayer { alpha = if (enabled) 1f else MotionTokens.disabledAlpha }
                .focusRing(focused && enabled, GeometryTokens.radius.md, colors.state.focusRing)
                .clip(shape)
                .background(colors.bg.surface)
                .border(GeometryTokens.stroke.hairline, colors.border.default, shape)
                .then(clickModifier),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = TypeTokens.action,
            color = colors.fg.primary,
            textAlign = TextAlign.Center,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = GeometryTokens.space.step2),
        )
        if (pressed && enabled) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}
