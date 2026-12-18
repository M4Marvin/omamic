package audio.omamic.design.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens

@Composable
fun OmamicBottomSheet(
    visible: Boolean,
    title: String,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
    actions: (@Composable ColumnScope.() -> Unit)? = null,
) {
    if (!visible) return
    val colors = LocalThemeColors.current
    val scrollState = rememberScrollState()
    val scrolled by remember { derivedStateOf { scrollState.value > 0 } }
    val shape =
        RoundedCornerShape(
            topStart = GeometryTokens.radius.xl,
            topEnd = GeometryTokens.radius.xl,
            bottomStart = GeometryTokens.radius.none,
            bottomEnd = GeometryTokens.radius.none,
        )
    Dialog(
        onDismissRequest = onDismissRequest,
        properties =
            DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize()) {
            Box(
                Modifier.matchParentSize()
                    .background(colors.scrim)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = onDismissRequest,
                    )
            )
            Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.statusBars)) {
                Box(
                    modifier =
                        modifier
                            .fillMaxWidth()
                            .align(Alignment.BottomCenter)
                            .pointerInput(Unit) { detectTapGestures {} }
                            .clip(shape)
                            .background(colors.bg.surfaceElevated)
                            .border(GeometryTokens.stroke.hairline, colors.border.default, shape)
                ) {
                    Column(
                        modifier =
                            Modifier.fillMaxWidth()
                                .windowInsetsPadding(WindowInsets.navigationBars)
                                .imePadding()
                                .padding(GeometryTokens.space.step5),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        Box(
                            modifier =
                                Modifier.align(Alignment.CenterHorizontally)
                                    .width(GeometryTokens.size.sheetHandleWidth)
                                    .height(GeometryTokens.size.sheetHandleHeight)
                                    .clip(RoundedCornerShape(GeometryTokens.radius.full))
                                    .background(colors.border.strong)
                        )
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                        ) {
                            Text(text = title, style = TypeTokens.title, color = colors.fg.primary)
                            if (scrolled) {
                                Box(
                                    modifier =
                                        Modifier.fillMaxWidth()
                                            .height(GeometryTokens.stroke.hairline)
                                            .background(colors.border.subtle)
                                )
                            }
                        }
                        Column(
                            modifier =
                                Modifier.fillMaxWidth()
                                    .weight(1f, fill = false)
                                    .verticalScroll(scrollState),
                            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                            content = content,
                        )
                        if (actions != null) {
                            Column(
                                modifier = Modifier.fillMaxWidth(),
                                verticalArrangement =
                                    Arrangement.spacedBy(GeometryTokens.space.step2),
                                content = actions,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun OmamicDialog(
    visible: Boolean,
    title: String,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
    actions: @Composable RowScope.() -> Unit,
) {
    if (!visible) return
    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.lg)
    Dialog(
        onDismissRequest = onDismissRequest,
        properties =
            DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize()) {
            Box(
                Modifier.matchParentSize()
                    .background(colors.scrim)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = onDismissRequest,
                    )
            )
            Box(
                modifier =
                    modifier
                        .fillMaxWidth()
                        .align(Alignment.Center)
                        .windowInsetsPadding(WindowInsets.safeDrawing)
                        .padding(horizontal = GeometryTokens.space.step4)
                        .pointerInput(Unit) { detectTapGestures {} }
                        .clip(shape)
                        .background(colors.bg.surfaceElevated)
                        .border(GeometryTokens.stroke.hairline, colors.border.default, shape)
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(GeometryTokens.space.step5),
                    verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                ) {
                    Text(text = title, style = TypeTokens.title, color = colors.fg.primary)
                    content()
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement =
                            Arrangement.spacedBy(GeometryTokens.space.step2, Alignment.End),
                        content = actions,
                    )
                }
            }
        }
    }
}
