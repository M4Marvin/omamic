package audio.omamic.design.components

import android.view.WindowManager
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import kotlinx.coroutines.launch

private const val SHEET_DISMISS_HEIGHT_FRACTION = 0.25f
private const val SHEET_DISMISS_VELOCITY_MULTIPLIER = 4f
private const val DIALOG_ENTER_MIN_SCALE = 0.96f

@Composable
fun OmamicBottomSheet(
    visible: Boolean,
    title: String,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    titleLeading: (@Composable () -> Unit)? = null,
    titleTrailing: (@Composable () -> Unit)? = null,
    header: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
    actions: (@Composable ColumnScope.() -> Unit)? = null,
) {
    var mounted by remember { mutableStateOf(visible) }
    if (visible) mounted = true
    val progress = remember { Animatable(0f) }
    val dragOffsetPx = remember { Animatable(0f) }
    LaunchedEffect(visible) {
        if (visible) {
            if (dragOffsetPx.value > 0f) {
                launch {
                    dragOffsetPx.animateTo(
                        targetValue = 0f,
                        animationSpec =
                            tween(durationMillis = MotionTokens.fast, easing = MotionTokens.easing),
                    )
                }
            }
            progress.animateTo(
                targetValue = 1f,
                animationSpec =
                    tween(durationMillis = MotionTokens.normal, easing = MotionTokens.easing),
            )
        } else if (mounted) {
            progress.animateTo(
                targetValue = 0f,
                animationSpec =
                    tween(durationMillis = MotionTokens.normal, easing = MotionTokens.easing),
            )
            dragOffsetPx.snapTo(0f)
            mounted = false
        }
    }
    if (!mounted) return

    val colors = LocalThemeColors.current
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val currentVisible = rememberUpdatedState(visible)
    val currentOnDismiss = rememberUpdatedState(onDismissRequest)
    var sheetHeightPx by remember { mutableFloatStateOf(0f) }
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
        ClearDialogWindowDim()
        Box(Modifier.fillMaxSize()) {
            Box(
                Modifier.matchParentSize()
                    .graphicsLayer { alpha = progress.value }
                    .background(colors.scrim)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        enabled = visible,
                        onClick = onDismissRequest,
                    )
            )
            Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.statusBars)) {
                Box(
                    modifier =
                        modifier
                            .fillMaxWidth()
                            .align(Alignment.BottomCenter)
                            .onSizeChanged { sheetHeightPx = it.height.toFloat() }
                            .graphicsLayer {
                                val slidePx =
                                    if (size.height > 0f) (1f - progress.value) * size.height
                                    else 0f
                                translationY = slidePx + dragOffsetPx.value
                            }
                            .pointerInput(Unit) { detectTapGestures {} }
                            .clip(shape)
                            .background(colors.bg.surfaceElevated)
                            .drawTopAndSideBorder(
                                cornerRadius = GeometryTokens.radius.xl,
                                strokeWidth = GeometryTokens.stroke.hairline,
                                color = colors.border.default,
                            )
                ) {
                    Column(
                        modifier =
                            Modifier.fillMaxWidth()
                                .windowInsetsPadding(WindowInsets.navigationBars)
                                .imePadding()
                                .padding(bottom = GeometryTokens.space.step5)
                    ) {
                        Column(
                            modifier =
                                Modifier.fillMaxWidth()
                                    .draggable(
                                        orientation = Orientation.Vertical,
                                        enabled = visible,
                                        state =
                                            rememberDraggableState { delta ->
                                                scope.launch {
                                                    dragOffsetPx.snapTo(
                                                        (dragOffsetPx.value + delta).coerceAtLeast(
                                                            0f
                                                        )
                                                    )
                                                }
                                            },
                                        onDragStopped = { velocity ->
                                            val heroPx =
                                                with(density) {
                                                    GeometryTokens.size.controlHero.toPx()
                                                }
                                            val distanceThreshold =
                                                if (sheetHeightPx > 0f) {
                                                    minOf(
                                                        sheetHeightPx *
                                                            SHEET_DISMISS_HEIGHT_FRACTION,
                                                        heroPx,
                                                    )
                                                } else {
                                                    heroPx
                                                }
                                            val velocityThreshold =
                                                heroPx * SHEET_DISMISS_VELOCITY_MULTIPLIER
                                            val shouldDismiss =
                                                dragOffsetPx.value >= distanceThreshold ||
                                                    (velocity >= velocityThreshold &&
                                                        dragOffsetPx.value > 0f)
                                            if (shouldDismiss) {
                                                currentOnDismiss.value()
                                                scope.launch {
                                                    withFrameNanos {}
                                                    if (currentVisible.value) {
                                                        dragOffsetPx.animateTo(
                                                            targetValue = 0f,
                                                            animationSpec =
                                                                tween(
                                                                    durationMillis =
                                                                        MotionTokens.fast,
                                                                    easing = MotionTokens.easing,
                                                                ),
                                                        )
                                                    }
                                                }
                                            } else {
                                                scope.launch {
                                                    dragOffsetPx.animateTo(
                                                        targetValue = 0f,
                                                        animationSpec =
                                                            tween(
                                                                durationMillis = MotionTokens.fast,
                                                                easing = MotionTokens.easing,
                                                            ),
                                                    )
                                                }
                                            }
                                        },
                                    )
                                    .padding(
                                        start = GeometryTokens.space.step5,
                                        top = GeometryTokens.space.step5,
                                        end = GeometryTokens.space.step5,
                                        bottom = GeometryTokens.space.step3,
                                    ),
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
                                verticalArrangement =
                                    Arrangement.spacedBy(GeometryTokens.space.step2),
                            ) {
                                if (header != null) {
                                    header()
                                } else if (titleLeading != null || titleTrailing != null) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement =
                                            Arrangement.spacedBy(GeometryTokens.space.step2),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        if (titleLeading != null) titleLeading()
                                        Text(
                                            text = title,
                                            style = TypeTokens.title,
                                            color = colors.fg.primary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f),
                                        )
                                        if (titleTrailing != null) titleTrailing()
                                    }
                                } else {
                                    Text(
                                        text = title,
                                        style = TypeTokens.title,
                                        color = colors.fg.primary,
                                    )
                                }
                                if (scrolled) {
                                    Box(
                                        modifier =
                                            Modifier.fillMaxWidth()
                                                .height(GeometryTokens.stroke.hairline)
                                                .background(colors.border.subtle)
                                    )
                                }
                            }
                        }
                        Column(
                            modifier =
                                Modifier.fillMaxWidth()
                                    .weight(1f, fill = false)
                                    .verticalScroll(scrollState)
                                    .padding(horizontal = GeometryTokens.space.step5),
                            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                            content = content,
                        )
                        if (actions != null) {
                            Column(
                                modifier =
                                    Modifier.fillMaxWidth()
                                        .padding(
                                            start = GeometryTokens.space.step5,
                                            top = GeometryTokens.space.step3,
                                            end = GeometryTokens.space.step5,
                                        ),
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun OmamicDialog(
    visible: Boolean,
    title: String,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
    actions: @Composable RowScope.() -> Unit,
) {
    var mounted by remember { mutableStateOf(visible) }
    if (visible) mounted = true
    val progress = remember { Animatable(0f) }
    LaunchedEffect(visible) {
        if (visible) {
            progress.animateTo(
                targetValue = 1f,
                animationSpec =
                    tween(durationMillis = MotionTokens.normal, easing = MotionTokens.easing),
            )
        } else if (mounted) {
            progress.animateTo(
                targetValue = 0f,
                animationSpec =
                    tween(durationMillis = MotionTokens.normal, easing = MotionTokens.easing),
            )
            mounted = false
        }
    }
    if (!mounted) return

    val colors = LocalThemeColors.current
    val shape = RoundedCornerShape(GeometryTokens.radius.lg)
    Dialog(
        onDismissRequest = onDismissRequest,
        properties =
            DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        ClearDialogWindowDim()
        Box(Modifier.fillMaxSize()) {
            Box(
                Modifier.matchParentSize()
                    .graphicsLayer { alpha = progress.value }
                    .background(colors.scrim)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        enabled = visible,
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
                        .graphicsLayer {
                            alpha = progress.value
                            val scale =
                                DIALOG_ENTER_MIN_SCALE +
                                    (1f - DIALOG_ENTER_MIN_SCALE) * progress.value
                            scaleX = scale
                            scaleY = scale
                        }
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
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement =
                            Arrangement.spacedBy(GeometryTokens.space.step2, Alignment.End),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                        content = { actions() },
                    )
                }
            }
        }
    }
}

@Composable
private fun ClearDialogWindowDim() {
    val view = LocalView.current
    SideEffect {
        val window = (view.parent as? DialogWindowProvider)?.window ?: return@SideEffect
        window.clearFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
        window.setDimAmount(0f)
    }
}

private fun Modifier.drawTopAndSideBorder(
    cornerRadius: Dp,
    strokeWidth: Dp,
    color: Color,
): Modifier = drawWithCache {
    val strokePx = strokeWidth.toPx()
    val halfStroke = strokePx / 2f
    val maxCorner = (size.width / 2f - halfStroke).coerceAtLeast(0f)
    val radius = (cornerRadius.toPx() - halfStroke).coerceIn(0f, maxCorner)
    val path =
        Path().apply {
            moveTo(halfStroke, size.height)
            lineTo(halfStroke, halfStroke + radius)
            if (radius > 0f) {
                arcTo(
                    rect =
                        Rect(
                            left = halfStroke,
                            top = halfStroke,
                            right = halfStroke + radius * 2f,
                            bottom = halfStroke + radius * 2f,
                        ),
                    startAngleDegrees = 180f,
                    sweepAngleDegrees = 90f,
                    forceMoveTo = false,
                )
            }
            lineTo(size.width - halfStroke - radius, halfStroke)
            if (radius > 0f) {
                arcTo(
                    rect =
                        Rect(
                            left = size.width - halfStroke - radius * 2f,
                            top = halfStroke,
                            right = size.width - halfStroke,
                            bottom = halfStroke + radius * 2f,
                        ),
                    startAngleDegrees = 270f,
                    sweepAngleDegrees = 90f,
                    forceMoveTo = false,
                )
            }
            lineTo(size.width - halfStroke, size.height)
        }
    val stroke = Stroke(width = strokePx)
    onDrawWithContent {
        drawContent()
        if (size.width > 0f && size.height > 0f) {
            drawPath(path = path, color = color, style = stroke)
        }
    }
}
