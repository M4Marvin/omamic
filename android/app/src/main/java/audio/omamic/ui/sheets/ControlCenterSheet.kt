package audio.omamic.ui.sheets

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import audio.omamic.BuildConfig
import audio.omamic.R
import audio.omamic.SessionState
import audio.omamic.UiState
import audio.omamic.design.components.GroupedListContainer
import audio.omamic.design.components.GroupedListDivider
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBottomSheet
import audio.omamic.design.components.OmamicSwitch
import audio.omamic.design.components.SecondaryButton
import audio.omamic.design.components.SegmentOption
import audio.omamic.design.components.SegmentedControl
import audio.omamic.design.components.focusRing
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalAppThemeController
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.ThemeMode
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.native.AudioInfo
import audio.omamic.native.Link
import audio.omamic.native.VoiceDraft
import audio.omamic.ui.captureSourceLabel
import audio.omamic.ui.console.MicChannelState
import audio.omamic.ui.console.PcAudioChannelState
import audio.omamic.ui.console.micState
import audio.omamic.ui.console.pcAudioState
import audio.omamic.ui.console.routeFallback
import audio.omamic.ui.suppressionLabelRes
import audio.omamic.ui.voiceRuntimeLabel
import java.util.Locale
import kotlinx.coroutines.delay

private enum class ThemeFilter {
    ALL,
    DARK,
    LIGHT,
}

@Composable
internal fun ControlCenterSheet(
    visible: Boolean,
    ui: UiState,
    keepScreenAwake: Boolean,
    hapticsEnabled: Boolean,
    onThemeSelected: (String) -> Unit,
    onHapticsChange: (Boolean) -> Unit,
    onKeepScreenAwakeChange: (Boolean) -> Unit,
    onOpenHarness: (() -> Unit)?,
    startAtDiagnostics: Boolean = false,
    onDismiss: () -> Unit,
) {
    val colors = LocalThemeColors.current
    val context = LocalContext.current
    val themeController = LocalAppThemeController.current
    val diagRequester = remember { BringIntoViewRequester() }
    LaunchedEffect(visible, startAtDiagnostics) {
        if (visible && startAtDiagnostics) {
            withFrameNanos {}
            withFrameNanos {}
            diagRequester.bringIntoView()
        }
    }
    var filter by rememberSaveable { mutableStateOf(ThemeFilter.ALL) }
    val railScroll = rememberScrollState()
    LaunchedEffect(filter) { railScroll.scrollTo(0) }
    val allThemes = ColorTokens.starterThemes
    val themes =
        allThemes.filter { theme ->
            when (filter) {
                ThemeFilter.ALL -> true
                ThemeFilter.DARK -> ColorTokens.theme(theme.id).mode == ThemeMode.DARK
                ThemeFilter.LIGHT -> ColorTokens.theme(theme.id).mode == ThemeMode.LIGHT
            }
        }
    val filterOptions =
        listOf(
            SegmentOption(ThemeFilter.ALL, stringResource(R.string.theme_filter_all)),
            SegmentOption(ThemeFilter.DARK, stringResource(R.string.theme_filter_dark)),
            SegmentOption(ThemeFilter.LIGHT, stringResource(R.string.theme_filter_light)),
        )
    val diagRows = diagnosticsRows(context, ui)
    val diagPlainText = diagRows.joinToString("\n") { (label, value) -> "$label: $value" }
    val diagTitle = stringResource(R.string.control_diagnostics)
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(2000)
            copied = false
        }
    }
    OmamicBottomSheet(
        visible = visible,
        title = stringResource(R.string.control_center_title),
        onDismissRequest = onDismiss,
        content = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            ) {
                Text(
                    text = stringResource(R.string.appearance).uppercase(),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                )
                SegmentedControl(
                    options = filterOptions,
                    selected = filter,
                    onSelect = { filter = it },
                )
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(railScroll),
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                ) {
                    themes.forEach { theme ->
                        ThemeCard(
                            themeId = theme.id,
                            name = theme.displayName,
                            selected = theme.id == themeController.themeId,
                            onClick = { onThemeSelected(theme.id) },
                        )
                    }
                }
                Text(
                    text = stringResource(R.string.control_behavior).uppercase(),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                )
                GroupedListContainer {
                    ListRow(
                        title = stringResource(R.string.keep_screen_awake),
                        onClick = { onKeepScreenAwakeChange(!keepScreenAwake) },
                        trailing = {
                            OmamicSwitch(
                                checked = keepScreenAwake,
                                onCheckedChange = onKeepScreenAwakeChange,
                            )
                        },
                    )
                    GroupedListDivider()
                    ListRow(
                        title = stringResource(R.string.haptic_feedback),
                        onClick = { onHapticsChange(!hapticsEnabled) },
                        trailing = {
                            OmamicSwitch(
                                checked = hapticsEnabled,
                                onCheckedChange = onHapticsChange,
                            )
                        },
                    )
                }
                Text(
                    text = stringResource(R.string.control_diagnostics).uppercase(),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                    modifier = Modifier.bringIntoViewRequester(diagRequester),
                )
                Box(
                    modifier =
                        Modifier.fillMaxWidth()
                            .clip(RoundedCornerShape(GeometryTokens.radius.md))
                            .background(colors.bg.surfaceSubtle)
                            .padding(GeometryTokens.space.step3)
                ) {
                    Column(modifier = Modifier.fillMaxWidth()) {
                        diagRows.forEach { (label, value) ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement =
                                    Arrangement.spacedBy(GeometryTokens.space.step2),
                                verticalAlignment = Alignment.Top,
                            ) {
                                Text(
                                    text = label,
                                    style = TypeTokens.monoMicro,
                                    color = colors.fg.muted,
                                    modifier = Modifier.weight(0.45f),
                                )
                                Text(
                                    text = value,
                                    style = TypeTokens.monoLabel,
                                    color = colors.fg.primary,
                                    textAlign = TextAlign.End,
                                    modifier = Modifier.weight(0.55f),
                                )
                            }
                        }
                    }
                }
                SecondaryButton(
                    text =
                        stringResource(
                            if (copied) R.string.action_copied else R.string.action_copy_diagnostics
                        ),
                    onClick = {
                        context
                            .getSystemService(ClipboardManager::class.java)
                            ?.setPrimaryClip(ClipData.newPlainText(diagTitle, diagPlainText))
                        copied = true
                    },
                )
                if (BuildConfig.DEBUG && onOpenHarness != null) {
                    ListRow(
                        title = stringResource(R.string.control_debug_harness),
                        subline = stringResource(R.string.control_debug_harness_description),
                        standalone = true,
                        onClick = {
                            onDismiss()
                            onOpenHarness()
                        },
                        trailing = {
                            Icon(
                                imageVector = OmamicIcons.CaretRight,
                                contentDescription = null,
                                modifier = Modifier.size(GeometryTokens.size.iconSm),
                                tint = colors.fg.muted,
                            )
                        },
                    )
                }
            }
        },
    )
}

@Composable
private fun ThemeCard(themeId: String, name: String, selected: Boolean, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val target = ColorTokens.theme(themeId)
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val borderColor = if (selected) colors.accent.primary else colors.border.subtle
    val borderWidth = if (selected) GeometryTokens.stroke.active else GeometryTokens.stroke.hairline
    Box(
        modifier =
            Modifier.width(GeometryTokens.size.themeCardWidth)
                .heightIn(min = GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clip(shape)
                .background(colors.bg.surface)
                .border(borderWidth, borderColor, shape)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(GeometryTokens.space.step2),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().height(GeometryTokens.size.themeSwatchHeight),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
            ) {
                listOf(
                        target.bg.canvas,
                        target.bg.surface,
                        target.fg.primary,
                        target.accent.primary,
                    )
                    .forEach { color ->
                        Box(
                            modifier =
                                Modifier.weight(1f)
                                    .fillMaxHeight()
                                    .clip(RoundedCornerShape(GeometryTokens.radius.xs))
                                    .background(color)
                                    .border(
                                        GeometryTokens.stroke.hairline,
                                        colors.border.subtle,
                                        RoundedCornerShape(GeometryTokens.radius.xs),
                                    )
                        )
                    }
            }
            Text(
                text = name,
                style = TypeTokens.monoLabel,
                color = colors.fg.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private fun diagnosticsRows(context: Context, ui: UiState): List<Pair<String, String>> {
    val snapshot = ui.snapshot
    val audio = snapshot?.audio
    val connection = connectionLabel(context, ui)
    val transport =
        when {
            ui.link == Link.WIFI -> context.getString(R.string.route_link_wifi)
            ui.link == Link.USB || ui.link == Link.TETHERED || ui.selectedOnUsb ->
                context.getString(R.string.route_link_usb)
            else -> context.getString(R.string.route_link_none)
        }
    val empty = context.getString(R.string.diag_empty)
    val rtt =
        snapshot?.rttMs?.let {
            context.getString(R.string.diag_rtt_value, String.format(Locale.US, "%.1f", it))
        } ?: empty
    val buffer =
        snapshot?.listeningStats?.bufferMs?.let {
            context.getString(R.string.diag_buffer_value, String.format(Locale.US, "%.1f", it))
        } ?: empty
    val drops =
        snapshot?.let {
            context.getString(
                R.string.diag_drops_value,
                it.captureDrops.toString(),
                it.transportDrops?.toString()
                    ?: context.getString(R.string.diag_drops_transport_unknown),
            )
        } ?: empty
    val xruns =
        audio?.let {
            context.getString(
                R.string.diag_xruns_value,
                it.inputXruns.toString(),
                it.outputXruns.toString(),
            )
        } ?: empty
    val sampleRate = formatSampleRate(context, ui, audio, empty)
    val routeMode = captureSourceLabel(context, ui.settings.source)
    val captureRoute =
        audio?.let { context.getString(R.string.diag_capture_route_value, routeMode, it.source) }
            ?: routeMode
    val denoiser =
        ui.voiceDraft?.let { draft: VoiceDraft ->
            context.getString(
                R.string.diag_denoiser_value,
                context.getString(suppressionLabelRes(draft.suppression)),
                voiceRuntimeLabel(context, snapshot?.desktopRoutes?.voiceRuntime),
            )
        } ?: empty
    val version = "${BuildConfig.VERSION_NAME} (${BuildConfig.FLAVOR}/${BuildConfig.BUILD_TYPE})"
    return listOf(
        context.getString(R.string.diag_connection) to connection,
        context.getString(R.string.diag_transport) to transport,
        context.getString(R.string.diag_rtt) to rtt,
        context.getString(R.string.diag_jitter_buffer) to buffer,
        context.getString(R.string.diag_drops) to drops,
        context.getString(R.string.diag_xruns) to xruns,
        context.getString(R.string.diag_sample_rate) to sampleRate,
        context.getString(R.string.diag_capture_route) to captureRoute,
        context.getString(R.string.diag_denoiser) to denoiser,
        context.getString(R.string.diag_version) to version,
    )
}

private fun connectionLabel(context: Context, ui: UiState): String {
    val mic = micState(ui)
    val pc = pcAudioState(ui)
    val compactPc = mic != MicChannelState.OFF
    val parts = buildList {
        when (mic) {
            MicChannelState.CONNECTING -> add(context.getString(R.string.diag_mic_connecting))
            MicChannelState.LIVE -> add(context.getString(R.string.diag_mic_live))
            MicChannelState.MUTED -> add(context.getString(R.string.diag_mic_muted))
            MicChannelState.OFF -> Unit
        }
        when (pc) {
            PcAudioChannelState.CONNECTING -> add(context.getString(R.string.diag_pc_connecting))
            PcAudioChannelState.LISTENING ->
                add(
                    context.getString(
                        if (compactPc) R.string.diag_pc_on else R.string.diag_pc_listening
                    )
                )
            PcAudioChannelState.OFF -> Unit
        }
    }
    return when {
        ui.pairingName != null -> context.getString(R.string.console_status_pairing)
        !ui.paired && !ui.connected -> context.getString(R.string.diag_status_unpaired)
        ui.state == SessionState.RECONNECTING ->
            context.getString(R.string.diag_status_reconnecting)
        routeFallback(ui) != null -> context.getString(R.string.console_status_fallback)
        ui.pending -> context.getString(R.string.diag_status_connecting)
        parts.isNotEmpty() -> parts.joinToString(" · ")
        else -> context.getString(R.string.diag_status_idle)
    }
}

private fun formatSampleRate(
    context: Context,
    ui: UiState,
    audio: AudioInfo?,
    empty: String,
): String {
    if (audio == null) return empty
    fun khz(rate: Int): String =
        context.getString(
            R.string.diag_rate_khz,
            if (rate % 1000 == 0) {
                (rate / 1000).toString()
            } else {
                String.format(Locale.US, "%.1f", rate / 1000f)
            },
        )
    val micRate =
        if (micState(ui) == MicChannelState.LIVE && audio.inputRate > 0) khz(audio.inputRate)
        else null
    val pcRate =
        if (pcAudioState(ui) == PcAudioChannelState.LISTENING && audio.outputRate > 0) {
            khz(audio.outputRate)
        } else {
            null
        }
    return when {
        micRate != null && pcRate != null ->
            if (micRate == pcRate) {
                context.getString(R.string.diag_rate_both_shared, micRate)
            } else {
                context.getString(R.string.diag_rate_both, micRate, pcRate)
            }
        micRate != null -> context.getString(R.string.diag_rate_mic, micRate)
        pcRate != null -> context.getString(R.string.diag_rate_pc_audio, pcRate)
        else -> empty
    }
}
