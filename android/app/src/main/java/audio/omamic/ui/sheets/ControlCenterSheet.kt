package audio.omamic.ui.sheets

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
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
import audio.omamic.design.components.OmamicBrandLockup
import audio.omamic.design.components.OmamicSwitch
import audio.omamic.design.components.SecondaryButton
import audio.omamic.design.components.SegmentOption
import audio.omamic.design.components.SegmentedControl
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.focusRing
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalAppThemeController
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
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

private const val privacyPolicyUrl = "https://omamic.m4marvin.com/privacy"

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
    var diagnosticsExpanded by rememberSaveable { mutableStateOf(startAtDiagnostics) }
    var wasVisible by rememberSaveable { mutableStateOf(false) }
    val diagRequester = remember { BringIntoViewRequester() }
    LaunchedEffect(visible, startAtDiagnostics) {
        if (visible && (!wasVisible || startAtDiagnostics)) {
            diagnosticsExpanded = startAtDiagnostics
            if (startAtDiagnostics) {
                withFrameNanos {}
                withFrameNanos {}
                diagRequester.bringIntoView()
            }
        }
        wasVisible = visible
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
    val diagDisplayRows = diagnosticsRows(context, ui, detailed = false)
    val diagCopyRows = diagnosticsRows(context, ui, detailed = true)
    val diagPlainText = diagCopyRows.joinToString("\n") { (label, value) -> "$label: $value" }
    val diagTitle = stringResource(R.string.control_diagnostics)
    val diagSummary = connectionLabel(context, ui)
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(MotionTokens.copiedBannerMillis)
            copied = false
        }
    }
    val sheetTitle = stringResource(R.string.control_center_title)
    OmamicBottomSheet(
        visible = visible,
        title = sheetTitle,
        header = {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OmamicBrandLockup(
                    markSize = GeometryTokens.size.brandMarkMd,
                    subtitle = sheetTitle,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "v${BuildConfig.VERSION_NAME}",
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        },
        onDismissRequest = onDismiss,
        content = {
            Text(
                text = stringResource(R.string.appearance).uppercase(),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
            )
            SegmentedControl(options = filterOptions, selected = filter, onSelect = { filter = it })
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(railScroll).selectableGroup(),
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
                        OmamicSwitch(checked = hapticsEnabled, onCheckedChange = onHapticsChange)
                    },
                )
                GroupedListDivider()
                ListRow(
                    title = stringResource(R.string.control_privacy_policy),
                    onClick = {
                        runCatching {
                            context.startActivity(
                                Intent(Intent.ACTION_VIEW, Uri.parse(privacyPolicyUrl))
                            )
                        }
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
            Column(
                modifier = Modifier.fillMaxWidth().bringIntoViewRequester(diagRequester),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            ) {
                ListRow(
                    title = diagTitle,
                    subline = if (diagnosticsExpanded) null else diagSummary,
                    doubleLine = !diagnosticsExpanded,
                    standalone = true,
                    onClick = { diagnosticsExpanded = !diagnosticsExpanded },
                    trailing = {
                        Icon(
                            imageVector =
                                if (diagnosticsExpanded) OmamicIcons.CaretUp
                                else OmamicIcons.CaretDown,
                            contentDescription = null,
                            modifier = Modifier.size(GeometryTokens.size.iconSm),
                            tint = colors.fg.secondary,
                        )
                    },
                )
                if (diagnosticsExpanded) {
                    SurfaceCard(
                        modifier = Modifier.fillMaxWidth(),
                        contentPadding = PaddingValues(GeometryTokens.space.step3),
                        containerColor = colors.bg.surfaceSubtle,
                    ) {
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                        ) {
                            diagDisplayRows.forEach { (label, value) ->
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
                                if (copied) R.string.action_copied
                                else R.string.action_copy_diagnostics
                            ),
                        onClick = {
                            context
                                .getSystemService(ClipboardManager::class.java)
                                ?.setPrimaryClip(ClipData.newPlainText(diagTitle, diagPlainText))
                            copied = true
                        },
                    )
                }
            }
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
        },
    )
}

@Composable
private fun ThemeCard(themeId: String, name: String, selected: Boolean, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val target = ColorTokens.theme(themeId)
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val containerColor = if (selected) colors.accent.subtle else colors.bg.surface
    val borderColor = if (selected) colors.accent.primary else colors.border.subtle
    val borderWidth = if (selected) GeometryTokens.stroke.active else GeometryTokens.stroke.hairline
    val nameColor = if (selected) colors.accent.onSubtle else colors.fg.primary
    Box(
        modifier =
            Modifier.width(GeometryTokens.size.themeCardWidth)
                .heightIn(min = GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clip(shape)
                .background(containerColor)
                .border(borderWidth, borderColor, shape)
                .selectable(
                    selected = selected,
                    interactionSource = source,
                    indication = null,
                    role = Role.RadioButton,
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
                                        target.border.subtle,
                                        RoundedCornerShape(GeometryTokens.radius.xs),
                                    )
                        )
                    }
            }
            Text(
                text = name,
                style = TypeTokens.monoLabel,
                color = nameColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (pressed) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

private fun diagnosticsRows(
    context: Context,
    ui: UiState,
    detailed: Boolean = false,
): List<Pair<String, String>> {
    val snapshot = ui.snapshot
    val audio = snapshot?.audio
    val connection = connectionLabel(context, ui)
    val transport =
        when {
            ui.link == Link.WIFI ->
                context.getString(
                    if (detailed) R.string.diag_transport_wifi_detail else R.string.route_link_wifi
                )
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
        if (detailed) {
            audio?.let {
                context.getString(R.string.diag_capture_route_value, routeMode, it.source)
            } ?: routeMode
        } else {
            routeMode
        }
    val denoiser =
        ui.voiceDraft?.let { draft: VoiceDraft ->
            context.getString(
                R.string.diag_denoiser_value,
                context.getString(suppressionLabelRes(draft.suppression)),
                voiceRuntimeLabel(context, snapshot?.desktopRoutes?.voiceRuntime),
            )
        } ?: empty
    val version =
        if (detailed) {
            "${BuildConfig.VERSION_NAME} (${BuildConfig.FLAVOR}/${BuildConfig.BUILD_TYPE})"
        } else {
            BuildConfig.VERSION_NAME
        }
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
