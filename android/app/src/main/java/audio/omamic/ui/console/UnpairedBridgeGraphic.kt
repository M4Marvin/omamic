package audio.omamic.ui.console

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.clearAndSetSemantics
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens

/**
 * Technical schematic illustration showing bidirectional audio bridging between a handheld device
 * and a desktop display when no peer is currently paired.
 */
@Composable
fun UnpairedBridgeGraphic(modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current

    Canvas(
        modifier =
            modifier
                .size(
                    width = GeometryTokens.size.unpairedGraphicWidth,
                    height = GeometryTokens.size.unpairedGraphicHeight,
                )
                .clearAndSetSemantics {}
    ) {
        val strokePx = GeometryTokens.stroke.graphic.toPx()
        val strokeHalf = strokePx / 2f
        val cornerRadius = CornerRadius(GeometryTokens.radius.xs.toPx())
        val nodeStroke = Stroke(width = strokePx)
        val arrowStroke = Stroke(width = strokePx, cap = StrokeCap.Round, join = StrokeJoin.Round)

        // Left node: portrait phone with centered top speaker notch.
        val phoneWidth = GeometryTokens.size.schematicPhoneWidth.toPx()
        val phoneHeight = GeometryTokens.size.schematicPhoneHeight.toPx()
        val phoneLeft = strokeHalf
        val phoneTop = (size.height - phoneHeight) / 2f
        val phoneSize = Size(phoneWidth, phoneHeight)
        val phoneTopLeft = Offset(phoneLeft, phoneTop)

        drawRoundRect(
            color = colors.bg.surfaceSubtle,
            topLeft = phoneTopLeft,
            size = phoneSize,
            cornerRadius = cornerRadius,
        )
        drawRoundRect(
            color = colors.fg.secondary,
            topLeft = phoneTopLeft,
            size = phoneSize,
            cornerRadius = cornerRadius,
            style = nodeStroke,
        )

        val notchWidth = GeometryTokens.size.schematicNotchWidth.toPx()
        val notchInset = GeometryTokens.size.schematicNotchInset.toPx()
        val phoneCenterX = phoneLeft + phoneWidth / 2f
        val notchY = phoneTop + notchInset
        drawLine(
            color = colors.fg.muted,
            start = Offset(phoneCenterX - notchWidth / 2f, notchY),
            end = Offset(phoneCenterX + notchWidth / 2f, notchY),
            strokeWidth = strokePx,
            cap = StrokeCap.Round,
        )

        // Right node: desktop display bezel with vertical neck and flat stand base.
        val monitorWidth = GeometryTokens.size.schematicMonitorWidth.toPx()
        val monitorHeight = GeometryTokens.size.schematicMonitorHeight.toPx()
        val standWidth = GeometryTokens.size.schematicStandWidth.toPx()
        val standHeight = GeometryTokens.size.schematicStandHeight.toPx()
        val monitorLeft = size.width - monitorWidth - strokeHalf
        val totalMonitorHeight = monitorHeight + standHeight
        val monitorTop = (size.height - totalMonitorHeight) / 2f
        val monitorSize = Size(monitorWidth, monitorHeight)
        val monitorTopLeft = Offset(monitorLeft, monitorTop)

        drawRoundRect(
            color = colors.bg.surfaceSubtle,
            topLeft = monitorTopLeft,
            size = monitorSize,
            cornerRadius = cornerRadius,
        )
        drawRoundRect(
            color = colors.fg.secondary,
            topLeft = monitorTopLeft,
            size = monitorSize,
            cornerRadius = cornerRadius,
            style = nodeStroke,
        )

        val monitorCenterX = monitorLeft + monitorWidth / 2f
        val monitorBottom = monitorTop + monitorHeight
        val standBaseY = monitorBottom + standHeight
        drawLine(
            color = colors.fg.secondary,
            start = Offset(monitorCenterX, monitorBottom),
            end = Offset(monitorCenterX, standBaseY),
            strokeWidth = strokePx,
            cap = StrokeCap.Round,
        )
        drawLine(
            color = colors.fg.secondary,
            start = Offset(monitorCenterX - standWidth / 2f, standBaseY),
            end = Offset(monitorCenterX + standWidth / 2f, standBaseY),
            strokeWidth = strokePx,
            cap = StrokeCap.Round,
        )

        // Center bridge: bidirectional dashed signal lines with open chevron arrowheads.
        val bridgeInset = GeometryTokens.size.schematicInset.toPx()
        val bridgeStartX = phoneLeft + phoneWidth + bridgeInset
        val bridgeEndX = monitorLeft - bridgeInset
        val bridgeCenterY = size.height / 2f
        val bridgeHalfGap = GeometryTokens.size.schematicBridgeGap.toPx() / 2f
        val topBridgeY = bridgeCenterY - bridgeHalfGap
        val bottomBridgeY = bridgeCenterY + bridgeHalfGap

        val dashEffect =
            PathEffect.dashPathEffect(
                floatArrayOf(
                    GeometryTokens.size.schematicDashLength.toPx(),
                    GeometryTokens.size.schematicDashGap.toPx(),
                ),
                0f,
            )
        val arrowSize = GeometryTokens.size.schematicArrowSize.toPx()

        // Top bridge line (voice to PC): dashed accent line + right-pointing open chevron.
        drawLine(
            color = colors.accent.primary,
            start = Offset(bridgeStartX, topBridgeY),
            end = Offset(bridgeEndX, topBridgeY),
            strokeWidth = strokePx,
            cap = StrokeCap.Round,
            pathEffect = dashEffect,
        )
        val rightChevron =
            Path().apply {
                moveTo(bridgeEndX - arrowSize, topBridgeY - arrowSize)
                lineTo(bridgeEndX, topBridgeY)
                lineTo(bridgeEndX - arrowSize, topBridgeY + arrowSize)
            }
        drawPath(path = rightChevron, color = colors.accent.primary, style = arrowStroke)

        // Bottom bridge line (PC audio to phone): dashed muted line + left-pointing open chevron.
        drawLine(
            color = colors.fg.muted,
            start = Offset(bridgeEndX, bottomBridgeY),
            end = Offset(bridgeStartX, bottomBridgeY),
            strokeWidth = strokePx,
            cap = StrokeCap.Round,
            pathEffect = dashEffect,
        )
        val leftChevron =
            Path().apply {
                moveTo(bridgeStartX + arrowSize, bottomBridgeY - arrowSize)
                lineTo(bridgeStartX, bottomBridgeY)
                lineTo(bridgeStartX + arrowSize, bottomBridgeY + arrowSize)
            }
        drawPath(path = leftChevron, color = colors.fg.muted, style = arrowStroke)
    }
}
