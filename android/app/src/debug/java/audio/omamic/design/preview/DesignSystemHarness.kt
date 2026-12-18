package audio.omamic.design.preview

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.R
import audio.omamic.design.components.ButtonSize
import audio.omamic.design.components.DangerButton
import audio.omamic.design.components.GhostButton
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.MetricBlock
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.components.OmamicDialog
import audio.omamic.design.components.OmamicSwitch
import audio.omamic.design.components.OmamicTopBar
import audio.omamic.design.components.PrimaryButton
import audio.omamic.design.components.SecondaryButton
import audio.omamic.design.components.SegmentOption
import audio.omamic.design.components.SegmentedControl
import audio.omamic.design.components.StatusPill
import audio.omamic.design.components.StatusPillTone
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.Tag
import audio.omamic.design.components.TextInput
import audio.omamic.design.components.TopBarAction
import audio.omamic.design.components.audio.LevelMeter
import audio.omamic.design.components.audio.LevelMeterVariant
import audio.omamic.design.components.audio.METER_MAX_DBFS
import audio.omamic.design.components.audio.METER_MIN_DBFS
import audio.omamic.design.components.audio.MeterBallistics
import audio.omamic.design.components.audio.PrecisionFader
import audio.omamic.design.components.audio.linearToDbfs
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalAppThemeController
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.ui.console.UnpairedBridgeGraphic
import java.util.Locale
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.delay

private data class Swatch(val label: String, val color: Color)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DesignSystemHarness() {
    val colors = LocalThemeColors.current
    val scrollState = rememberScrollState()
    val scrolled by remember { derivedStateOf { scrollState.value > 0 } }
    var sheetOpen by rememberSaveable { mutableStateOf(false) }
    var dialogOpen by rememberSaveable { mutableStateOf(false) }
    Box(Modifier.fillMaxSize().background(colors.bg.canvas)) {
        Column(Modifier.fillMaxSize().imePadding()) {
            OmamicTopBar(
                title = "Design System",
                scrolled = scrolled,
                actions =
                    listOf(
                        TopBarAction(
                            contentDescription = "Close",
                            onClick = {},
                            icon = {
                                Icon(
                                    imageVector = OmamicIcons.X,
                                    contentDescription = null,
                                    modifier = Modifier.size(GeometryTokens.size.iconMd),
                                )
                            },
                        ),
                        TopBarAction(
                            contentDescription = "Microphone",
                            onClick = {},
                            icon = {
                                Icon(
                                    imageVector = OmamicIcons.Microphone,
                                    contentDescription = null,
                                    modifier = Modifier.size(GeometryTokens.size.iconMd),
                                )
                            },
                        ),
                    ),
                modifier = Modifier.statusBarsPadding(),
            )
            Column(
                modifier =
                    Modifier.weight(1f)
                        .fillMaxWidth()
                        .verticalScroll(scrollState)
                        .padding(horizontal = GeometryTokens.space.step4)
                        .padding(vertical = GeometryTokens.space.step4),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step4),
            ) {
                ThemeAndSurfaceSection()
                TypographySection()
                PrimitiveMatrixSection(
                    onOpenSheet = { sheetOpen = true },
                    onOpenDialog = { dialogOpen = true },
                )
                EdgeToEdgeSection()
                AudioConsoleInstrumentsSection()
                IconsAndUnpairedSchematicSection()
            }
            Box(
                modifier =
                    Modifier.fillMaxWidth()
                        .navigationBarsPadding()
                        .padding(
                            horizontal = GeometryTokens.space.step4,
                            vertical = GeometryTokens.space.step3,
                        )
            ) {
                PrimaryButton(text = "Continue", onClick = {}, size = ButtonSize.LARGE)
            }
        }
    }
    OmamicBottomSheet(
        visible = sheetOpen,
        title = "Route options",
        onDismissRequest = { sheetOpen = false },
        content = {
            Text(
                text = "Choose the audio route for this session.",
                style = TypeTokens.body,
                color = colors.fg.secondary,
            )
            GroupedListContainer {
                ListRow(
                    title = "System default",
                    subline = "Follow the computer's active output",
                    onClick = {},
                    trailing = {
                        Text(
                            text = "Auto",
                            style = TypeTokens.monoValue,
                            color = colors.fg.secondary,
                        )
                    },
                )
                GroupedListDivider()
                ListRow(
                    title = "USB headset",
                    subline = "192.0.2.4",
                    onClick = {},
                    trailing = { Tag("USB") },
                )
            }
        },
        actions = {
            PrimaryButton(text = "Done", onClick = { sheetOpen = false })
            SecondaryButton(text = "Cancel", onClick = { sheetOpen = false })
        },
    )
    OmamicDialog(
        visible = dialogOpen,
        title = "Forget computer?",
        onDismissRequest = { dialogOpen = false },
        content = {
            Text(
                text = "This removes the computer from this phone.",
                style = TypeTokens.body,
                color = colors.fg.secondary,
            )
        },
        actions = {
            GhostButton(text = "Cancel", onClick = { dialogOpen = false }, fillWidth = false)
            DangerButton(
                text = "Forget",
                onClick = { dialogOpen = false },
                destructiveConfirm = true,
                fillWidth = false,
            )
        },
    )
}

@Composable
private fun HarnessSection(title: String, content: @Composable ColumnScope.() -> Unit) {
    val colors = LocalThemeColors.current
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
    ) {
        Text(text = title, style = TypeTokens.title, color = colors.fg.primary)
        content()
    }
}

@Composable
private fun HarnessCaption(text: String, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    Text(text = text, style = TypeTokens.monoMicro, color = colors.fg.muted, modifier = modifier)
}

@Composable
private fun StateHeader(labels: List<String>) {
    val colors = LocalThemeColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
    ) {
        labels.forEach { label ->
            Text(
                text = label,
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun rememberForcedSource(
    pressed: Boolean = false,
    focused: Boolean = false,
): MutableInteractionSource {
    val source = remember { MutableInteractionSource() }
    LaunchedEffect(source, pressed, focused) {
        withFrameNanos {}
        if (pressed) source.emit(PressInteraction.Press(Offset.Zero))
        if (focused) source.emit(FocusInteraction.Focus())
    }
    return source
}

@Composable
private fun ThemeAndSurfaceSection() {
    val controller = LocalAppThemeController.current
    val colors = LocalThemeColors.current
    val themeScroll = rememberScrollState()
    val referenceIds =
        listOf("osaka-jade", "flexoki-light", "lupine", "rose-pine", "white", "vantablack")
    val themes = remember {
        ColorTokens.starterThemes.sortedBy { theme ->
            referenceIds.indexOf(theme.id).let { index ->
                if (index >= 0) index else referenceIds.size
            }
        }
    }
    HarnessSection("1 · Theme & surface ladder") {
        Text(
            text = "${controller.themeId} · ${colors.mode.name.lowercase()}",
            style = TypeTokens.monoValue,
            color = colors.fg.secondary,
        )
        Row(
            modifier = Modifier.fillMaxWidth().horizontalScroll(themeScroll),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        ) {
            themes.forEach { theme ->
                val selected = theme.id == controller.themeId
                val shape = RoundedCornerShape(GeometryTokens.radius.xs)
                Box(
                    modifier =
                        Modifier.heightIn(min = GeometryTokens.size.hitMin)
                            .clickable(
                                interactionSource = remember { MutableInteractionSource() },
                                indication = null,
                                role = Role.Button,
                                onClick = { controller.switchTo(theme.id) },
                            ),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier =
                            Modifier.clip(shape)
                                .background(
                                    if (selected) colors.accent.subtle else colors.bg.surfaceSubtle
                                )
                                .border(
                                    GeometryTokens.stroke.hairline,
                                    if (selected) colors.accent.primary else colors.border.subtle,
                                    shape,
                                )
                                .padding(
                                    horizontal = GeometryTokens.space.step2,
                                    vertical = GeometryTokens.space.step1,
                                )
                    ) {
                        Text(
                            text = theme.displayName,
                            style = TypeTokens.monoLabel,
                            color = if (selected) colors.accent.onSubtle else colors.fg.secondary,
                        )
                    }
                }
            }
        }
        SurfaceLadder()
    }
}

@Composable
private fun SurfaceLadder() {
    val colors = LocalThemeColors.current
    val swatches =
        listOf(
            Swatch("bg.canvas", colors.bg.canvas),
            Swatch("bg.surface", colors.bg.surface),
            Swatch("bg.surfaceElevated", colors.bg.surfaceElevated),
            Swatch("bg.surfaceSubtle", colors.bg.surfaceSubtle),
            Swatch("fg.primary", colors.fg.primary),
            Swatch("fg.secondary", colors.fg.secondary),
            Swatch("fg.muted", colors.fg.muted),
            Swatch("border.subtle", colors.border.subtle),
            Swatch("border.default", colors.border.default),
            Swatch("border.strong", colors.border.strong),
            Swatch("accent.primary", colors.accent.primary),
            Swatch("accent.subtle", colors.accent.subtle),
            Swatch("positive", colors.status.positive),
            Swatch("positiveSubtle", colors.status.positiveSubtle),
            Swatch("warning", colors.status.warning),
            Swatch("warningSubtle", colors.status.warningSubtle),
            Swatch("danger", colors.status.danger),
            Swatch("dangerSubtle", colors.status.dangerSubtle),
        )
    Column(verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2)) {
        swatches.chunked(2).forEach { row ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
            ) {
                row.forEach { swatch ->
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    ) {
                        val shape = RoundedCornerShape(GeometryTokens.radius.sm)
                        Box(
                            modifier =
                                Modifier.fillMaxWidth()
                                    .height(GeometryTokens.size.controlMd)
                                    .clip(shape)
                                    .background(swatch.color)
                                    .border(
                                        GeometryTokens.stroke.hairline,
                                        colors.border.default,
                                        shape,
                                    )
                        )
                        Text(
                            text = swatch.label,
                            style = TypeTokens.monoMicro,
                            color = colors.fg.muted,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                repeat(2 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun TypographySection() {
    val colors = LocalThemeColors.current
    val samples =
        listOf(
            "type.display" to TypeTokens.display,
            "type.title" to TypeTokens.title,
            "type.heading" to TypeTokens.heading,
            "type.body" to TypeTokens.body,
            "type.bodySmall" to TypeTokens.bodySmall,
            "type.action" to TypeTokens.action,
            "type.monoMetric" to TypeTokens.monoMetric,
            "type.monoValue" to TypeTokens.monoValue,
            "type.monoLabel" to TypeTokens.monoLabel,
            "type.monoMicro" to TypeTokens.monoMicro,
        )
    var timer by remember { mutableStateOf("00:00.00") }
    var readout by remember { mutableStateOf("+0.0 dB") }
    LaunchedEffect(Unit) {
        val start = SystemClock.elapsedRealtime()
        while (true) {
            val elapsed = SystemClock.elapsedRealtime() - start
            val minutes = elapsed / 60_000
            val seconds = (elapsed / 1_000) % 60
            val centis = (elapsed / 10) % 100
            timer = String.format(Locale.US, "%02d:%02d.%02d", minutes, seconds, centis)
            readout = String.format(Locale.US, "%+.1f dB", 6.0 * sin(elapsed / 700.0))
            delay(50)
        }
    }
    HarnessSection("2 · Typography & live mono stress") {
        samples.forEach { (name, style) ->
            Column(verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1)) {
                HarnessCaption("$name · ${styleMetadata(style)}")
                Text(
                    text =
                        if (name.startsWith("type.mono")) "00:00.00 0123456789 +12.4 dB"
                        else "The quick brown fox 0123456789",
                    style = style,
                    color = colors.fg.primary,
                )
            }
        }
        HarnessCaption("Satoshi optical weights · 500 / 600 / 700")
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
        ) {
            listOf(
                    FontWeight.Medium to "500",
                    FontWeight.SemiBold to "600",
                    FontWeight.Bold to "700",
                )
                .forEach { (weight, label) ->
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    ) {
                        HarnessCaption("Satoshi $label")
                        Text(
                            text = "Aa 012",
                            style = TypeTokens.display.copy(fontWeight = weight),
                            color = colors.fg.primary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step4),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
            ) {
                HarnessCaption("monoMetric · 50 ms ticker")
                Text(text = timer, style = TypeTokens.monoMetric, color = colors.fg.primary)
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
            ) {
                HarnessCaption("monoValue · live readout")
                Text(text = readout, style = TypeTokens.monoValue, color = colors.fg.primary)
            }
        }
    }
}

private fun styleMetadata(style: TextStyle): String {
    val size = style.fontSize.value.toInt()
    val lineHeight = style.lineHeight.value.toInt()
    val weight = style.fontWeight?.weight ?: 0
    return "size $size / line $lineHeight / weight $weight"
}

@Composable
@OptIn(ExperimentalLayoutApi::class)
private fun PrimitiveMatrixSection(onOpenSheet: () -> Unit, onOpenDialog: () -> Unit) {
    val colors = LocalThemeColors.current
    val options =
        listOf(
            SegmentOption("sans", "Sans"),
            SegmentOption("mono", "Mono"),
            SegmentOption("value", "Value"),
        )
    val pressedSegment = rememberForcedSource(pressed = true)
    val focusedSegment = rememberForcedSource(focused = true)
    var sheetSwitch by rememberSaveable { mutableStateOf(false) }
    var restValue by rememberSaveable { mutableStateOf("192.168.1.4") }
    var focusedValue by rememberSaveable { mutableStateOf("192.168.1.4") }
    var errorValue by rememberSaveable { mutableStateOf("10.0.0") }
    val focusedInput = rememberForcedSource(focused = true)
    val pressedList = rememberForcedSource(pressed = true)
    val focusedList = rememberForcedSource(focused = true)
    val pressedSwitch = rememberForcedSource(pressed = true)
    val focusedSwitch = rememberForcedSource(focused = true)
    HarnessSection("3 · 10-primitive state matrix") {
        HarnessCaption("SurfaceCard")
        SurfaceCard {
            Text(text = "Resting card", style = TypeTokens.heading, color = colors.fg.primary)
            Text(
                text = "Flat surface, hairline border.",
                style = TypeTokens.bodySmall,
                color = colors.fg.secondary,
            )
        }
        SurfaceCard(selected = true) {
            Text(text = "Selected card", style = TypeTokens.heading, color = colors.accent.onSubtle)
            Text(
                text = "Accent fill and active stroke.",
                style = TypeTokens.bodySmall,
                color = colors.accent.onSubtle,
            )
        }
        SurfaceCard(enabled = false) {
            Text(text = "Disabled card", style = TypeTokens.heading, color = colors.fg.primary)
        }

        HarnessCaption("GroupedListContainer · inset dividers")
        GroupedListContainer {
            ListRow(
                title = "Resting row",
                subline = "Two-line membership",
                doubleLine = true,
                onClick = {},
                trailing = { Text(text = "12 ms", style = TypeTokens.monoValue) },
            )
            GroupedListDivider()
            ListRow(
                title = "Switch row",
                subline = "Trailing control",
                trailing = {
                    OmamicSwitch(checked = sheetSwitch, onCheckedChange = { sheetSwitch = it })
                },
            )
            GroupedListDivider()
            ListRow(
                title = "Selected row",
                selected = true,
                onClick = {},
                trailing = { StatusPill("Live", StatusPillTone.POSITIVE, showDot = true) },
            )
        }

        HarnessCaption("ListRow · Resting / Pressed / Selected / Focused / Disabled")
        ListRow(
            title = "Resting row",
            subline = "Standalone surface",
            standalone = true,
            onClick = {},
            trailing = { Text(text = "24 ms", style = TypeTokens.monoValue) },
        )
        ListRow(
            title = "Pressed row",
            subline = "Pressed fill overlay",
            standalone = true,
            onClick = {},
            interactionSource = pressedList,
            trailing = { Text(text = "24 ms", style = TypeTokens.monoValue) },
        )
        ListRow(
            title = "Selected row",
            subline = "Accent fill + active stroke",
            standalone = true,
            selected = true,
            onClick = {},
            trailing = { Text(text = "24 ms", style = TypeTokens.monoValue) },
        )
        ListRow(
            title = "Focused row",
            subline = "2 dp focus ring, 2 dp offset",
            standalone = true,
            onClick = {},
            interactionSource = focusedList,
            trailing = { Text(text = "24 ms", style = TypeTokens.monoValue) },
        )
        ListRow(
            title = "Disabled row",
            subline = "Content alpha 0.40",
            standalone = true,
            enabled = false,
            onClick = {},
            trailing = { Text(text = "24 ms", style = TypeTokens.monoValue) },
        )

        HarnessCaption("Buttons · Resting / Pressed / Focused / Disabled")
        StateHeader(listOf("Rest", "Press", "Focus", "Off"))
        ButtonMatrixRow { enabled, source ->
            PrimaryButton(
                text = "Save",
                onClick = {},
                enabled = enabled,
                interactionSource = source,
            )
        }
        ButtonMatrixRow { enabled, source ->
            SecondaryButton(
                text = "Back",
                onClick = {},
                enabled = enabled,
                interactionSource = source,
            )
        }
        ButtonMatrixRow { enabled, source ->
            GhostButton(text = "Skip", onClick = {}, enabled = enabled, interactionSource = source)
        }
        ButtonMatrixRow { enabled, source ->
            DangerButton(text = "Del", onClick = {}, enabled = enabled, interactionSource = source)
        }
        ButtonMatrixRow { enabled, source ->
            DangerButton(
                text = "OK",
                onClick = {},
                enabled = enabled,
                destructiveConfirm = true,
                interactionSource = source,
            )
        }

        HarnessCaption("Switch · Off / On / Pressed / Focused / Disabled")
        StateHeader(listOf("Off", "On", "Press", "Focus", "Off"))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        ) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                OmamicSwitch(checked = false, onCheckedChange = {})
            }
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                OmamicSwitch(checked = true, onCheckedChange = {})
            }
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                OmamicSwitch(
                    checked = true,
                    onCheckedChange = {},
                    interactionSource = pressedSwitch,
                )
            }
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                OmamicSwitch(
                    checked = false,
                    onCheckedChange = {},
                    interactionSource = focusedSwitch,
                )
            }
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                OmamicSwitch(checked = false, onCheckedChange = {}, enabled = false)
            }
        }

        HarnessCaption("SegmentedControl · concentric 12 / 4 / 8")
        HarnessCaption("Selected")
        SegmentedControl(options = options, selected = "mono", onSelect = {})
        HarnessCaption("Pressed")
        SegmentedControl(
            options = options,
            selected = "mono",
            onSelect = {},
            interactionSources = mapOf("mono" to pressedSegment),
        )
        HarnessCaption("Focused")
        SegmentedControl(
            options = options,
            selected = "mono",
            onSelect = {},
            interactionSources = mapOf("mono" to focusedSegment),
        )
        HarnessCaption("Disabled")
        SegmentedControl(options = options, selected = "mono", onSelect = {}, enabled = false)

        HarnessCaption("StatusPill & Tag")
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        ) {
            StatusPill("Live", StatusPillTone.POSITIVE, showDot = true)
            StatusPill("Positive", StatusPillTone.POSITIVE)
            StatusPill("Warning", StatusPillTone.WARNING)
            StatusPill("Danger", StatusPillTone.DANGER)
            StatusPill("Neutral", StatusPillTone.NEUTRAL)
            StatusPill("Disabled", StatusPillTone.POSITIVE, enabled = false)
            Tag("USB")
            Tag("v3")
            Tag("Disabled", enabled = false)
        }

        HarnessCaption("MetricBlock")
        SurfaceCard {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step4),
            ) {
                MetricBlock(
                    value = "128",
                    label = "buffer",
                    unit = "ms",
                    modifier = Modifier.weight(1f),
                )
                MetricBlock(
                    value = "-12.4",
                    label = "gain",
                    unit = "dB",
                    recessed = true,
                    modifier = Modifier.weight(1f),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step4),
            ) {
                MetricBlock(
                    value = "1,024",
                    label = "drops",
                    large = false,
                    modifier = Modifier.weight(1f),
                )
                MetricBlock(
                    value = "0",
                    label = "late",
                    large = false,
                    enabled = false,
                    modifier = Modifier.weight(1f),
                )
            }
        }

        HarnessCaption("TextInput")
        TextInput(
            value = restValue,
            onValueChange = { restValue = it },
            label = "Address",
            helper = "Desktop IPv4 address",
            mono = true,
        )
        TextInput(
            value = focusedValue,
            onValueChange = { focusedValue = it },
            label = "Focused field",
            helper = "Focus border + ring",
            mono = true,
            interactionSource = focusedInput,
        )
        TextInput(
            value = errorValue,
            onValueChange = { errorValue = it },
            label = "Error field",
            error = "Enter a valid address",
            mono = true,
        )
        TextInput(
            value = "192.168.1.4",
            onValueChange = {},
            label = "Disabled field",
            helper = "Unavailable while disconnected",
            enabled = false,
            mono = true,
        )

        HarnessCaption("BottomSheet & Dialog")
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        ) {
            SecondaryButton(
                text = "Open sheet",
                onClick = onOpenSheet,
                modifier = Modifier.weight(1f),
            )
            SecondaryButton(
                text = "Open dialog",
                onClick = onOpenDialog,
                modifier = Modifier.weight(1f),
            )
        }
        HarnessCaption("TopBar is pinned above; scroll to toggle the bottom hairline.")
    }
}

@Composable
private fun ButtonMatrixRow(
    button: @Composable (enabled: Boolean, source: MutableInteractionSource?) -> Unit
) {
    val pressed = rememberForcedSource(pressed = true)
    val focused = rememberForcedSource(focused = true)
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
    ) {
        Box(Modifier.weight(1f)) { button(true, null) }
        Box(Modifier.weight(1f)) { button(true, pressed) }
        Box(Modifier.weight(1f)) { button(true, focused) }
        Box(Modifier.weight(1f)) { button(false, null) }
    }
}

@Composable
private fun EdgeToEdgeSection() {
    val colors = LocalThemeColors.current
    var imeValue by rememberSaveable { mutableStateOf("") }
    HarnessSection("4 · Edge-to-edge safe area & keyboard IME") {
        Text(
            text =
                "TopBar clears the status inset. The pinned CTA clears the gesture bar. " +
                    "Focus the input below to check IME clearance.",
            style = TypeTokens.body,
            color = colors.fg.secondary,
        )
        TextInput(
            value = imeValue,
            onValueChange = { imeValue = it },
            label = "Keyboard test",
            helper = "This field should stay above the soft keyboard.",
            placeholder = "Type here",
            interactionSource = remember { MutableInteractionSource() },
        )
    }
}

@Composable
private fun AudioConsoleInstrumentsSection() {
    val colors = LocalThemeColors.current
    val ballistics = remember { MeterBallistics() }
    val level = remember { mutableFloatStateOf(METER_MIN_DBFS) }
    val peak = remember { mutableFloatStateOf(METER_MIN_DBFS) }
    val clipLatched = remember { mutableStateOf(false) }
    var muted by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        var startNanos = 0L
        while (true) {
            withFrameNanos { now ->
                if (startNanos == 0L) startNanos = now
                val seconds = (now - startNanos) / 1_000_000_000f
                val db = simulatedLevelDbfs(seconds)
                ballistics.update(db, now / 1_000_000L)
                level.floatValue = db
                peak.floatValue = ballistics.peakDbfs
                if (clipLatched.value != ballistics.clipLatched) {
                    clipLatched.value = ballistics.clipLatched
                }
            }
        }
    }
    val clearClip = {
        ballistics.clearClip()
        clipLatched.value = false
    }
    var gainDb by remember { mutableFloatStateOf(0f) }
    var monitorPercent by remember { mutableFloatStateOf(75f) }
    var lastTap by remember { mutableStateOf("none") }
    var transportState by remember { mutableStateOf(TransportPadState.LIVE) }
    var elapsedSeconds by remember { mutableLongStateOf(252L) }
    LaunchedEffect(transportState) {
        while (
            transportState == TransportPadState.LIVE || transportState == TransportPadState.MUTED
        ) {
            delay(MotionTokens.clockTickMillis)
            elapsedSeconds += 1
        }
    }
    val chainNodes =
        listOf(
            SignalChainNode(
                code = "MIC",
                value = "Auto",
                state = SignalChainNodeState.ACTIVE,
                onClick = { lastTap = "MIC" },
            ),
            SignalChainNode(
                code = "DSP",
                value = "DFN3",
                state = SignalChainNodeState.ACTIVE,
                onClick = { lastTap = "DSP" },
            ),
            SignalChainNode(
                code = "GAIN",
                value = "Fallback",
                state = SignalChainNodeState.WARNING,
                onClick = { lastTap = "GAIN" },
            ),
            SignalChainNode(
                code = "MON",
                value = "OFF",
                state = SignalChainNodeState.BYPASSED,
                onClick = { lastTap = "MON" },
            ),
        )
    val transportOptions =
        listOf(
            SegmentOption(TransportPadState.IDLE, "Idle"),
            SegmentOption(TransportPadState.CONNECTING, "Conn"),
            SegmentOption(TransportPadState.LIVE, "Live"),
            SegmentOption(TransportPadState.MUTED, "Muted"),
        )
    HarnessSection("5 · Audio Console Instruments") {
        HarnessCaption("LevelMeter · primary + compact · simulated oscillator")
        SurfaceCard(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(text = "Live level", style = TypeTokens.heading, color = colors.fg.primary)
                Text(text = "OSC", style = TypeTokens.monoMicro, color = colors.fg.muted)
            }
            Spacer(Modifier.height(GeometryTokens.space.step3))
            LevelMeter(
                levelDbfsProvider = { level.floatValue },
                peakDbfsProvider = { peak.floatValue },
                muted = muted,
                clipLatched = clipLatched.value,
                onClearClip = clearClip,
                hapticsEnabled = true,
            )
            Spacer(Modifier.height(GeometryTokens.space.step3))
            Text(text = "Compact", style = TypeTokens.bodySmall, color = colors.fg.secondary)
            Spacer(Modifier.height(GeometryTokens.space.step1))
            LevelMeter(
                levelDbfsProvider = { level.floatValue },
                peakDbfsProvider = { peak.floatValue },
                muted = muted,
                variant = LevelMeterVariant.COMPACT,
                clipLatched = false,
                onClearClip = null,
                showClipBadge = false,
            )
            Spacer(Modifier.height(GeometryTokens.space.step3))
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Muted input",
                    style = TypeTokens.body,
                    color = colors.fg.primary,
                    modifier = Modifier.weight(1f),
                )
                OmamicSwitch(checked = muted, onCheckedChange = { muted = it })
            }
            Spacer(Modifier.height(GeometryTokens.space.step2))
            SecondaryButton(text = "Clear clip", onClick = clearClip, fillWidth = false)
        }
        HarnessCaption("PrecisionFader · bipolar / unipolar / disabled")
        SurfaceCard(modifier = Modifier.fillMaxWidth()) {
            PrecisionFader(
                label = "Input gain",
                value = gainDb,
                onValueChange = { gainDb = it },
                valueFormatter = { formatSignedDb(it) },
                minValue = -12f,
                maxValue = 12f,
                defaultValue = 0f,
                detentValue = 0f,
                bipolar = true,
            )
            Spacer(Modifier.height(GeometryTokens.space.step3))
            PrecisionFader(
                label = "Monitor volume",
                value = monitorPercent,
                onValueChange = { monitorPercent = it },
                valueFormatter = { "${it.roundToInt()}%" },
                minValue = 0f,
                maxValue = 100f,
                defaultValue = 75f,
            )
            Spacer(Modifier.height(GeometryTokens.space.step3))
            PrecisionFader(
                label = "Disabled fader",
                value = 0f,
                onValueChange = {},
                valueFormatter = { formatSignedDb(it) },
                minValue = -12f,
                maxValue = 12f,
                defaultValue = 0f,
                detentValue = 0f,
                bipolar = true,
                enabled = false,
            )
        }
        HarnessCaption("SignalChainStrip · active / warning / bypassed")
        SignalChainStrip(nodes = chainNodes)
        Text(text = "Last tap: $lastTap", style = TypeTokens.monoValue, color = colors.fg.secondary)
        HarnessCaption("ConsoleTransportPad · switchable states")
        SegmentedControl(
            options = transportOptions,
            selected = transportState,
            onSelect = { transportState = it },
        )
        Spacer(Modifier.height(GeometryTokens.space.step1))
        ConsoleTransportPad(
            state = transportState,
            onMainClick = {
                transportState =
                    when (transportState) {
                        TransportPadState.IDLE -> TransportPadState.CONNECTING
                        TransportPadState.LIVE -> TransportPadState.MUTED
                        TransportPadState.MUTED -> TransportPadState.LIVE
                        else -> transportState
                    }
            },
            idleLabel = "Start Mic",
            companionLabel =
                when (transportState) {
                    TransportPadState.IDLE -> "Pair"
                    TransportPadState.CONNECTING,
                    TransportPadState.RECONNECTING -> "Cancel"
                    TransportPadState.LIVE,
                    TransportPadState.MUTED -> "Stop"
                },
            onCompanionClick = {
                transportState =
                    if (transportState == TransportPadState.IDLE) TransportPadState.CONNECTING
                    else TransportPadState.IDLE
            },
            elapsedSeconds = elapsedSeconds,
            mainIcon = {
                Icon(
                    imageVector = OmamicIcons.Microphone,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconMd),
                )
            },
        )
    }
}

@Composable
private fun IconsAndUnpairedSchematicSection() {
    val colors = LocalThemeColors.current
    val allIcons: List<ImageVector> =
        listOf(
            OmamicIcons.SlidersHorizontal,
            OmamicIcons.CaretDown,
            OmamicIcons.CaretUp,
            OmamicIcons.CaretRight,
            OmamicIcons.Microphone,
            OmamicIcons.MicrophoneSlash,
            OmamicIcons.Headphones,
            OmamicIcons.SpeakerHigh,
            OmamicIcons.X,
            OmamicIcons.ArrowClockwise,
            OmamicIcons.Copy,
            OmamicIcons.Check,
            OmamicIcons.Warning,
            OmamicIcons.Desktop,
        )
    HarnessSection("6 · Icons & Unpaired Schematic") {
        HarnessCaption("OmamicIcons · 14 geometric vectors")
        SurfaceCard(modifier = Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3)) {
                allIcons.chunked(7).forEach { rowIcons ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceEvenly,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        rowIcons.forEach { icon ->
                            Icon(
                                imageVector = icon,
                                contentDescription = null,
                                tint = colors.fg.primary,
                                modifier = Modifier.size(GeometryTokens.size.iconMd),
                            )
                        }
                    }
                }
            }
        }
        HarnessCaption("UnpairedBridgeGraphic · unpaired state card")
        UnpairedPreviewCard(showNearbyNone = false, modifier = Modifier.fillMaxWidth())
    }
}

@Composable
private fun UnpairedPreviewCard(showNearbyNone: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding = PaddingValues(GeometryTokens.space.step5),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
        ) {
            UnpairedBridgeGraphic()
            Text(
                text = stringResource(R.string.console_unpaired_title),
                style = TypeTokens.title,
                color = colors.fg.primary,
                textAlign = TextAlign.Center,
            )
            Text(
                text = stringResource(R.string.console_unpaired_body),
                style = TypeTokens.bodySmall,
                color = colors.fg.secondary,
                textAlign = TextAlign.Center,
            )
            if (showNearbyNone) {
                Text(
                    text = stringResource(R.string.console_nearby_none),
                    style = TypeTokens.bodySmall,
                    color = colors.fg.secondary,
                    textAlign = TextAlign.Center,
                )
            }
            PrimaryButton(
                text = stringResource(R.string.console_pair_computer),
                onClick = {},
                fillWidth = true,
            )
        }
    }
}

/** Full-screen debug preview of the unpaired bridge card for theme and hardware QA. */
@Composable
fun UnpairedSchematicPreviewScreen() {
    val colors = LocalThemeColors.current
    Box(
        modifier =
            Modifier.fillMaxSize()
                .background(colors.bg.canvas)
                .safeDrawingPadding()
                .padding(horizontal = GeometryTokens.space.step4),
        contentAlignment = Alignment.Center,
    ) {
        UnpairedPreviewCard(
            showNearbyNone = true,
            modifier =
                Modifier.widthIn(max = GeometryTokens.size.unpairedCardMaxWidth).fillMaxWidth(),
        )
    }
}

private fun simulatedLevelDbfs(seconds: Float): Float {
    val carrier = 0.5f + 0.5f * sin(seconds * 2.1f)
    val swell = 0.25f + 0.75f * (0.5f + 0.5f * sin(seconds * 0.31f - 1.1f))
    val phase = seconds % 8f
    val base = 0.004f + 0.82f * carrier * swell
    val linear = if (phase in 2.2f..2.34f) 0.985f else base.coerceAtMost(0.99f)
    return linearToDbfs(linear).coerceIn(METER_MIN_DBFS, METER_MAX_DBFS)
}

private fun formatSignedDb(value: Float): String {
    val rounded = (value * 10f).roundToInt() / 10f
    val sign = if (rounded > 0f) "+" else ""
    return "$sign${String.format(Locale.US, "%.1f", rounded)} dB"
}
