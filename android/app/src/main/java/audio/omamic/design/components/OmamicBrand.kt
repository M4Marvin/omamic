package audio.omamic.design.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import audio.omamic.R
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens

private const val MARK_VIEW_UNITS = 59f
private const val MARK_STROKE_UNITS = 8f
private const val MARK_ARC_DIAMETER_UNITS = MARK_VIEW_UNITS - MARK_STROKE_UNITS
private const val MARK_RING_START_DEG = -82.5f
private const val MARK_RING_SWEEP_DEG = 345f
private const val MARK_BAR_WIDTH_UNITS = 7.5f
private const val MARK_BAR_CORNER_UNITS = 2f
private const val MARK_LEFT_BAR_X_OFFSET_UNITS = -10.5f
private const val MARK_LEFT_BAR_TOP_OFFSET_UNITS = -14f
private const val MARK_LEFT_BAR_HEIGHT_UNITS = 28f
private const val MARK_RIGHT_BAR_X_OFFSET_UNITS = 3f
private const val MARK_RIGHT_BAR_TOP_OFFSET_UNITS = -5f
private const val MARK_RIGHT_BAR_HEIGHT_UNITS = 19f

@Composable
fun OmamicMark(
    modifier: Modifier = Modifier,
    size: Dp = GeometryTokens.size.brandMarkSm,
    ringColor: Color = LocalThemeColors.current.fg.primary,
    barAccentColor: Color = LocalThemeColors.current.accent.primary,
    barSecondaryColor: Color = ringColor,
    contentDescription: String? = null,
) {
    val semanticsModifier =
        if (contentDescription != null) {
            Modifier.semantics {
                this.contentDescription = contentDescription
                this.role = Role.Image
            }
        } else {
            Modifier
        }
    Canvas(modifier = modifier.size(size).then(semanticsModifier)) {
        val diameter = this.size.minDimension
        if (diameter <= 0f) return@Canvas
        val unit = diameter / MARK_VIEW_UNITS
        val centerX = this.size.width / 2f
        val centerY = this.size.height / 2f
        val strokeWidth = MARK_STROKE_UNITS * unit
        val arcDiameter = MARK_ARC_DIAMETER_UNITS * unit
        val arcTopLeft = Offset(centerX - arcDiameter / 2f, centerY - arcDiameter / 2f)
        drawArc(
            color = ringColor,
            startAngle = MARK_RING_START_DEG,
            sweepAngle = MARK_RING_SWEEP_DEG,
            useCenter = false,
            topLeft = arcTopLeft,
            size = Size(arcDiameter, arcDiameter),
            style = Stroke(width = strokeWidth, cap = StrokeCap.Butt),
        )
        val barWidth = MARK_BAR_WIDTH_UNITS * unit
        val barCorner = CornerRadius(MARK_BAR_CORNER_UNITS * unit, MARK_BAR_CORNER_UNITS * unit)
        drawRoundRect(
            color = barAccentColor,
            topLeft =
                Offset(
                    centerX + MARK_LEFT_BAR_X_OFFSET_UNITS * unit,
                    centerY + MARK_LEFT_BAR_TOP_OFFSET_UNITS * unit,
                ),
            size = Size(barWidth, MARK_LEFT_BAR_HEIGHT_UNITS * unit),
            cornerRadius = barCorner,
        )
        drawRoundRect(
            color = barSecondaryColor,
            topLeft =
                Offset(
                    centerX + MARK_RIGHT_BAR_X_OFFSET_UNITS * unit,
                    centerY + MARK_RIGHT_BAR_TOP_OFFSET_UNITS * unit,
                ),
            size = Size(barWidth, MARK_RIGHT_BAR_HEIGHT_UNITS * unit),
            cornerRadius = barCorner,
        )
    }
}

@Composable
fun OmamicBrandLockup(
    modifier: Modifier = Modifier,
    markSize: Dp = GeometryTokens.size.brandMarkSm,
    ringColor: Color = LocalThemeColors.current.fg.primary,
    barAccentColor: Color = LocalThemeColors.current.accent.primary,
    wordmarkColor: Color = LocalThemeColors.current.fg.primary,
    showWordmark: Boolean = true,
    subtitle: String? = null,
) {
    val colors = LocalThemeColors.current
    val appName = stringResource(R.string.app_name)
    val wordmarkStyle =
        if (markSize >= GeometryTokens.size.brandMarkMd) TypeTokens.title else TypeTokens.heading
    val hasSubtitle = !subtitle.isNullOrBlank()
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
    ) {
        OmamicMark(
            size = markSize,
            ringColor = ringColor,
            barAccentColor = barAccentColor,
            barSecondaryColor = ringColor,
            contentDescription = if (showWordmark || hasSubtitle) null else appName,
        )
        if (showWordmark && hasSubtitle) {
            Column {
                Text(
                    text = appName,
                    style = wordmarkStyle,
                    color = wordmarkColor,
                    maxLines = 1,
                    softWrap = false,
                )
                Text(
                    text = subtitle,
                    style = TypeTokens.bodySmall,
                    color = colors.fg.secondary,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        } else if (showWordmark) {
            Text(
                text = appName,
                style = wordmarkStyle,
                color = wordmarkColor,
                maxLines = 1,
                softWrap = false,
            )
        } else if (hasSubtitle) {
            Text(
                text = subtitle,
                style = TypeTokens.bodySmall,
                color = colors.fg.secondary,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
