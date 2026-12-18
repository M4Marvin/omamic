package audio.omamic.ui.sheets

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.UiState
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.components.OmamicSwitch
import audio.omamic.design.components.SegmentOption
import audio.omamic.design.components.SegmentedControl
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.audio.LevelMeter
import audio.omamic.design.components.audio.LevelMeterVariant
import audio.omamic.design.components.audio.PrecisionFader
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.native.Suppression
import audio.omamic.native.VoiceDraft
import audio.omamic.native.VoiceEdit
import audio.omamic.ui.captureSourceLabel
import audio.omamic.ui.captureSourceOptions
import audio.omamic.ui.console.MeterController
import audio.omamic.ui.console.MicChannelState
import audio.omamic.ui.console.micState
import audio.omamic.ui.suppressionLabel
import audio.omamic.ui.voiceRuntimeIsWarning
import audio.omamic.ui.voiceRuntimeLabel
import java.util.Locale
import kotlin.math.roundToInt

@Composable
internal fun VoiceDspSheet(
    visible: Boolean,
    ui: UiState,
    controller: SessionController,
    meter: MeterController,
    hapticsEnabled: Boolean,
    onDismiss: () -> Unit,
) {
    LaunchedEffect(visible) { if (visible) controller.refreshRoutes() }
    val colors = LocalThemeColors.current
    val draft = ui.voiceDraft
    OmamicBottomSheet(
        visible = visible,
        title = stringResource(R.string.voice_title),
        onDismissRequest = onDismiss,
        content = {
            if (draft == null) {
                Text(
                    text = stringResource(R.string.voice_connect_hint),
                    style = TypeTokens.body,
                    color = colors.fg.secondary,
                )
            } else {
                VoiceControls(
                    ui = ui,
                    draft = draft,
                    controller = controller,
                    meter = meter,
                    hapticsEnabled = hapticsEnabled,
                )
            }
            PhoneInputModeSection(ui = ui, controller = controller, enabled = !ui.inUse)
        },
    )
}

@Composable
private fun VoiceControls(
    ui: UiState,
    draft: VoiceDraft,
    controller: SessionController,
    meter: MeterController,
    hapticsEnabled: Boolean,
) {
    val colors = LocalThemeColors.current
    val resources = LocalResources.current
    val routes = ui.snapshot?.desktopRoutes
    val controlEnabled = ui.connected && !ui.inUse
    val algorithms = routes?.suppressionAlgorithms.orEmpty()
    val suppressionOptions =
        listOf(Suppression.NONE, Suppression.RNNOISE, Suppression.DEEP_FILTER_NET).map { value ->
            SegmentOption(
                value = value,
                label = suppressionLabel(value),
                enabled =
                    controlEnabled && (value == Suppression.NONE || algorithms.contains(value)),
            )
        }
    val micLive = micState(ui) == MicChannelState.LIVE
    val peakText =
        if (micLive) {
            String.format(Locale.US, "%.1f", meter.readoutDbfs())
        } else {
            stringResource(R.string.console_peak_placeholder)
        }
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.voice_input_meter).uppercase(),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            Row(
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(text = peakText, style = TypeTokens.monoLabel, color = colors.fg.primary)
                Text(
                    text = stringResource(R.string.console_db),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                )
            }
        }
        LevelMeter(
            levelDbfsProvider = meter::levelDbfs,
            peakDbfsProvider = meter::peakDbfs,
            variant = LevelMeterVariant.COMPACT,
            muted = ui.settings.muted,
            clipLatched = meter.clipLatched,
            onClearClip = meter::clearClip,
            hapticsEnabled = hapticsEnabled,
            showClipBadge = true,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    Text(
        text = stringResource(R.string.voice_denoiser).uppercase(),
        style = TypeTokens.monoMicro,
        color = colors.fg.muted,
    )
    SegmentedControl(
        options = suppressionOptions,
        selected = draft.suppression,
        onSelect = { value -> controller.voiceEdit(VoiceEdit.Suppression(value)) },
        enabled = controlEnabled,
    )
    val runtime = routes?.voiceRuntime
    if (voiceRuntimeIsWarning(runtime)) {
        SurfaceCard(
            modifier = Modifier.fillMaxWidth(),
            cornerRadius = GeometryTokens.radius.sm,
            contentPadding = PaddingValues(GeometryTokens.space.step3),
            containerColor = colors.status.warningSubtle,
            borderColor = colors.status.warning,
        ) {
            Text(
                text = voiceRuntimeLabel(runtime),
                style = TypeTokens.bodySmall,
                color = colors.status.warning,
            )
        }
    }
    if (ui.voicePending.isNotEmpty()) {
        Text(
            text = stringResource(R.string.voice_pending),
            style = TypeTokens.monoMicro,
            color = colors.fg.muted,
        )
    }
    GroupedListContainer {
        ListRow(
            title = stringResource(R.string.voice_high_pass),
            subline = stringResource(R.string.voice_high_pass_description),
            doubleLine = true,
            enabled = controlEnabled,
            onClick = { controller.voiceEdit(VoiceEdit.HighPass(!draft.highPass)) },
            trailing = {
                OmamicSwitch(
                    checked = draft.highPass,
                    onCheckedChange = { controller.voiceEdit(VoiceEdit.HighPass(it)) },
                    enabled = controlEnabled,
                )
            },
        )
        GroupedListDivider()
        ListRow(
            title = stringResource(R.string.voice_gate),
            subline = stringResource(R.string.voice_gate_description),
            doubleLine = true,
            enabled = controlEnabled,
            onClick = { controller.voiceEdit(VoiceEdit.VoiceGate(!draft.voiceGate)) },
            trailing = {
                OmamicSwitch(
                    checked = draft.voiceGate,
                    onCheckedChange = { controller.voiceEdit(VoiceEdit.VoiceGate(it)) },
                    enabled = controlEnabled,
                )
            },
        )
        GroupedListDivider()
        ListRow(
            title = stringResource(R.string.automatic_level),
            subline = stringResource(R.string.automatic_level_description),
            doubleLine = true,
            enabled = controlEnabled,
            onClick = { controller.voiceEdit(VoiceEdit.AutoLeveling(!draft.autoLeveling)) },
            trailing = {
                OmamicSwitch(
                    checked = draft.autoLeveling,
                    onCheckedChange = { controller.voiceEdit(VoiceEdit.AutoLeveling(it)) },
                    enabled = controlEnabled,
                )
            },
        )
    }
    Text(
        text = stringResource(R.string.voice_equalizer).uppercase(),
        style = TypeTokens.monoMicro,
        color = colors.fg.muted,
    )
    EqCurve(gains = draft.eq.map { it.toInt() })
    val bands = listOf(R.string.voice_eq_low, R.string.voice_eq_mid, R.string.voice_eq_high)
    bands.forEachIndexed { index, labelRes ->
        PrecisionFader(
            label = stringResource(labelRes),
            value = draft.eq.getOrElse(index) { 0 }.toFloat(),
            onValueChange = { value ->
                controller.voiceEdit(
                    VoiceEdit.Eq(
                        band = index.toUByte(),
                        gain = value.roundToInt().coerceIn(-12, 12).toByte(),
                    )
                )
            },
            valueFormatter = {
                resources.getString(R.string.voice_eq_db_value, formatSignedDbValue(it))
            },
            minValue = -12f,
            maxValue = 12f,
            defaultValue = 0f,
            detentValue = 0f,
            bipolar = true,
            enabled = controlEnabled,
            hapticsEnabled = hapticsEnabled,
        )
    }
}

@Composable
private fun PhoneInputModeSection(ui: UiState, controller: SessionController, enabled: Boolean) {
    val colors = LocalThemeColors.current
    var expanded by rememberSaveable { mutableStateOf(false) }
    ListRow(
        title = stringResource(R.string.voice_input_advanced),
        subline = captureSourceLabel(ui.settings.source),
        doubleLine = true,
        standalone = true,
        onClick = { expanded = !expanded },
        trailing = {
            Icon(
                imageVector = if (expanded) OmamicIcons.CaretUp else OmamicIcons.CaretDown,
                contentDescription = null,
                modifier = Modifier.size(GeometryTokens.size.iconSm),
                tint = colors.fg.secondary,
            )
        },
    )
    if (expanded) {
        GroupedListContainer {
            captureSourceOptions.forEachIndexed { index, option ->
                ListRow(
                    title = stringResource(option.title),
                    subline = stringResource(option.description),
                    doubleLine = true,
                    selected = ui.settings.source == option.value,
                    enabled = enabled,
                    onClick = {
                        val current = controller.view.value
                        controller.edit(current.settings.copy(source = option.value))
                        controller.applyGains()
                    },
                )
                if (index < captureSourceOptions.lastIndex) GroupedListDivider()
            }
        }
    }
}

@Composable
private fun EqCurve(gains: List<Int>, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val flat = gains.all { it == 0 }
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    Column(
        modifier =
            modifier
                .fillMaxWidth()
                .clip(shape)
                .background(colors.bg.surfaceSubtle)
                .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
                .padding(
                    horizontal = GeometryTokens.space.step3,
                    vertical = GeometryTokens.space.step2,
                ),
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
    ) {
        Canvas(Modifier.fillMaxWidth().height(GeometryTokens.size.eqCurveHeight)) {
            val width = size.width
            val height = size.height
            val centerY = height / 2f
            val hairline = GeometryTokens.stroke.hairline.toPx()
            val activeStroke = GeometryTokens.stroke.active.toPx()
            val verticalPadding = GeometryTokens.space.step1.toPx()
            drawLine(
                color = colors.border.default,
                start = Offset(0f, centerY),
                end = Offset(width, centerY),
                strokeWidth = hairline,
            )
            val low = gains.getOrElse(0) { 0 }.coerceIn(-12, 12)
            val mid = gains.getOrElse(1) { 0 }.coerceIn(-12, 12)
            val high = gains.getOrElse(2) { 0 }.coerceIn(-12, 12)
            fun yFor(gain: Int): Float = centerY - (gain / 12f) * (height / 2f - verticalPadding)
            val yLow = yFor(low)
            val yMid = yFor(mid)
            val yHigh = yFor(high)
            val startX = width * 0.08f
            val lowX = width * 0.24f
            val midX = width * 0.5f
            val highX = width * 0.76f
            val endX = width * 0.92f
            val path =
                Path().apply {
                    moveTo(startX, yLow)
                    lineTo(lowX, yLow)
                    cubicTo(width * 0.34f, yLow, width * 0.44f, yMid, midX, yMid)
                    cubicTo(width * 0.56f, yMid, width * 0.66f, yHigh, highX, yHigh)
                    lineTo(endX, yHigh)
                }
            drawPath(
                path = path,
                color = if (flat) colors.border.default else colors.accent.primary,
                style = Stroke(width = activeStroke),
            )
        }
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(
                text = stringResource(R.string.voice_eq_marker_low),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            Text(
                text = stringResource(R.string.voice_eq_marker_mid),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            Text(
                text = stringResource(R.string.voice_eq_marker_high),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
        }
    }
}

private fun formatSignedDbValue(value: Float): String {
    val rounded = (value * 10f).roundToInt() / 10f
    val sign = if (rounded > 0f) "+" else ""
    return "$sign${String.format(Locale.US, "%.1f", rounded)}"
}
