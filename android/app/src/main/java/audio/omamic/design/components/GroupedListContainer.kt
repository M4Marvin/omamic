package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens

internal val LocalInGroupedList = staticCompositionLocalOf { false }

@Composable
fun GroupedListContainer(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    Box(
        modifier =
            modifier
                .clip(shape)
                .background(colors.bg.surface)
                .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
    ) {
        CompositionLocalProvider(LocalInGroupedList provides true) { Column(content = content) }
    }
}

@Composable
fun GroupedListDivider(modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    Box(
        modifier =
            modifier
                .fillMaxWidth()
                .padding(horizontal = GeometryTokens.space.step4)
                .height(GeometryTokens.stroke.hairline)
                .background(colors.border.subtle)
    )
}
