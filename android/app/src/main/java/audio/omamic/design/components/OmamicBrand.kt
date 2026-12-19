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
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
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

private const val MARK_VIEW_UNITS = 51f
private const val MARK_RING_STROKE_UNITS = 5.5f
private const val MARK_RING_RADIUS_UNITS = 22.75f
private const val MARK_CAPSULE_ANGLE_DEG = -35f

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
        drawCircle(
            color = ringColor,
            radius = MARK_RING_RADIUS_UNITS * unit,
            center = Offset(centerX, centerY),
            style = Stroke(width = MARK_RING_STROKE_UNITS * unit),
        )
        rotate(degrees = MARK_CAPSULE_ANGLE_DEG, pivot = Offset(centerX, centerY)) {
            drawRect(
                color = barSecondaryColor,
                topLeft = Offset(centerX - 22f * unit, centerY - 2.25f * unit),
                size = Size(9f * unit, 4.5f * unit),
            )
            val rearBodyPath =
                Path().apply {
                    addRoundRect(
                        RoundRect(
                            left = centerX - 14.5f * unit,
                            top = centerY - 8f * unit,
                            right = centerX - 3f * unit,
                            bottom = centerY + 8f * unit,
                            topLeftCornerRadius = CornerRadius(3.5f * unit),
                            topRightCornerRadius = CornerRadius.Zero,
                            bottomRightCornerRadius = CornerRadius.Zero,
                            bottomLeftCornerRadius = CornerRadius(3.5f * unit),
                        )
                    )
                }
            drawPath(rearBodyPath, color = barSecondaryColor)
            val frontDomePath =
                Path().apply {
                    addRoundRect(
                        RoundRect(
                            left = centerX + 0.5f * unit,
                            top = centerY - 8f * unit,
                            right = centerX + 16.5f * unit,
                            bottom = centerY + 8f * unit,
                            topLeftCornerRadius = CornerRadius.Zero,
                            topRightCornerRadius = CornerRadius(8f * unit),
                            bottomRightCornerRadius = CornerRadius(8f * unit),
                            bottomLeftCornerRadius = CornerRadius.Zero,
                        )
                    )
                }
            drawPath(frontDomePath, color = barAccentColor)
        }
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
