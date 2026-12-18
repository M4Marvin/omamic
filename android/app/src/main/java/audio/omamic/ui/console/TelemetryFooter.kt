package audio.omamic.ui.console

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Constraints
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens

internal fun groupTelemetryTokens(
    tokenWidths: List<Int>,
    separatorWidth: Int,
    gap: Int,
    maxWidth: Int,
): List<List<Int>> {
    if (tokenWidths.isEmpty()) return emptyList()
    val separatorBlock = separatorWidth + gap * 2
    val lines = mutableListOf<List<Int>>()
    var current = mutableListOf<Int>()
    var currentWidth = 0
    tokenWidths.forEachIndexed { index, tokenWidth ->
        val addition = if (current.isEmpty()) tokenWidth else separatorBlock + tokenWidth
        if (current.isNotEmpty() && currentWidth + addition > maxWidth) {
            lines.add(current)
            current = mutableListOf(index)
            currentWidth = tokenWidth
        } else {
            current.add(index)
            currentWidth += addition
        }
    }
    if (current.isNotEmpty()) lines.add(current)
    return lines
}

@Composable
internal fun TelemetryFooter(
    segments: List<String>,
    modifier: Modifier = Modifier,
    textColor: Color = LocalThemeColors.current.fg.muted,
) {
    if (segments.isEmpty()) return
    val separator = "·"
    Layout(
        modifier = modifier.fillMaxWidth(),
        content = {
            segments.forEachIndexed { index, segment ->
                Text(
                    text = segment,
                    style = TypeTokens.monoLabel,
                    color = textColor,
                    maxLines = 1,
                    softWrap = false,
                )
                if (index < segments.lastIndex) {
                    Text(
                        text = separator,
                        style = TypeTokens.monoLabel,
                        color = textColor,
                        maxLines = 1,
                        softWrap = false,
                        modifier = Modifier.clearAndSetSemantics {},
                    )
                }
            }
        },
    ) { measurables, constraints ->
        val gap = GeometryTokens.space.step3.roundToPx()
        val lineGap = GeometryTokens.space.step1.roundToPx()
        val placeables = measurables.map { it.measure(Constraints()) }
        val tokenPlaceables = List(segments.size) { placeables[it * 2] }
        val separators = List((segments.size - 1).coerceAtLeast(0)) { placeables[it * 2 + 1] }
        val separatorWidth = separators.firstOrNull()?.width ?: 0
        val lines =
            groupTelemetryTokens(
                tokenWidths = tokenPlaceables.map { it.width },
                separatorWidth = separatorWidth,
                gap = gap,
                maxWidth = constraints.maxWidth,
            )
        val tokenHeight = tokenPlaceables.maxOfOrNull { it.height } ?: 0
        val separatorHeight = separators.maxOfOrNull { it.height } ?: tokenHeight
        val totalHeight = lines.size * tokenHeight + (lines.size - 1) * lineGap
        fun lineWidth(line: List<Int>): Int =
            line.sumOf { tokenPlaceables[it].width } +
                (line.size - 1).coerceAtLeast(0) * (separatorWidth + gap * 2)
        val width =
            if (constraints.hasBoundedWidth) {
                constraints.maxWidth
            } else {
                lines.maxOfOrNull(::lineWidth) ?: 0
            }
        layout(width, totalHeight) {
            var y = 0
            for (line in lines) {
                var x = ((width - lineWidth(line)) / 2).coerceAtLeast(0)
                line.forEachIndexed { position, tokenIndex ->
                    val token = tokenPlaceables[tokenIndex]
                    token.place(x, y + (tokenHeight - token.height) / 2)
                    x += token.width
                    if (position < line.lastIndex) {
                        val separatorPlaceable = separators[tokenIndex]
                        x += gap
                        separatorPlaceable.place(x, y + (tokenHeight - separatorHeight) / 2)
                        x += separatorWidth + gap
                    }
                }
                y += tokenHeight + lineGap
            }
        }
    }
}
