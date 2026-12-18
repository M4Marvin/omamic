package audio.omamic.ui.console

import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.SessionState
import audio.omamic.Settings
import audio.omamic.UiState
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.PrimaryButton
import audio.omamic.design.components.StatusPill
import audio.omamic.design.components.StatusPillTone
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.Tag
import audio.omamic.design.components.audio.LevelScope
import audio.omamic.design.components.audio.PrecisionFader
import audio.omamic.design.components.audio.performDetentHaptic
import audio.omamic.design.components.focusRing
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.native.Failure
import audio.omamic.native.Suppression
import audio.omamic.ui.captureSourceLabel
import audio.omamic.ui.eqIsFlat
import audio.omamic.ui.sheets.ControlCenterSheet
import audio.omamic.ui.sheets.HostPairingSheet
import audio.omamic.ui.sheets.PcAudioOutputSheet
import audio.omamic.ui.sheets.VoiceDspSheet
import audio.omamic.ui.suppressionLabel
import java.util.Locale
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

private enum class ConsoleSheet {
    HOST,
    VOICE,
    PC_OUTPUT,
    CONTROL,
}

private enum class AlertTone {
    WARNING,
    DANGER,
}

private data class ConsoleAlert(
    val text: String,
    val tone: AlertTone,
    val actionLabel: String? = null,
    val onAction: (() -> Unit)? = null,
)

@Composable
internal fun ConsoleScreen(
    ui: UiState,
    controller: SessionController,
    hapticsEnabled: Boolean,
    keepScreenAwake: Boolean,
    micPermissionGranted: Boolean,
    micPermanentlyDenied: Boolean,
    onThemeSelected: (String) -> Unit,
    onHapticsChange: (Boolean) -> Unit,
    onKeepScreenAwakeChange: (Boolean) -> Unit,
    onRequestMicPermission: () -> Unit,
    onOpenAppSettings: () -> Unit,
    onOpenHarness: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val meter =
        rememberMeterController(
            controller = controller,
            active = ui.microphoneRunning && !ui.settings.muted,
        )
    val mic = micState(ui)
    val pc = pcAudioState(ui)
    var sheet by rememberSaveable { mutableStateOf<ConsoleSheet?>(null) }
    var startControlAtDiagnostics by rememberSaveable { mutableStateOf(false) }
    var lastAttemptedStart by remember { mutableStateOf<Settings?>(null) }
    val openHosts: () -> Unit = { sheet = ConsoleSheet.HOST }
    val openVoice: () -> Unit = { sheet = ConsoleSheet.VOICE }
    val openPcOutput: () -> Unit = { sheet = ConsoleSheet.PC_OUTPUT }
    val openControl: () -> Unit = {
        startControlAtDiagnostics = false
        sheet = ConsoleSheet.CONTROL
    }
    val openDiagnostics: () -> Unit = {
        startControlAtDiagnostics = true
        sheet = ConsoleSheet.CONTROL
    }
    LaunchedEffect(ui.pairingName) { if (ui.pairingName != null) sheet = ConsoleSheet.HOST }
    val alert =
        consoleAlert(
            ui = ui,
            micPermissionGranted = micPermissionGranted,
            micPermanentlyDenied = micPermanentlyDenied,
            onRequestMicPermission = onRequestMicPermission,
            onOpenAppSettings = onOpenAppSettings,
            onOpenHosts = openHosts,
            controller = controller,
            takeoverSettings = lastAttemptedStart,
        )
    LaunchedEffect(controller, ui.connected) {
        if (ui.connected) {
            controller.refreshRoutes()
            while (true) {
                delay(1000)
                controller.refreshReadings()
            }
        }
    }
    val startMic: () -> Unit = {
        val current = controller.view.value
        if (!current.connected) {
            controller.connect()
        } else {
            val next = current.settings.copy(mic = true, muted = false, takeover = null)
            lastAttemptedStart = next
            controller.authorize(next)
        }
    }
    val stopMic: () -> Unit = {
        lastAttemptedStart = null
        val current = controller.view.value
        val keepPcAudio = current.settings.playback || current.listeningRunning
        if (keepPcAudio) {
            controller.authorize(
                current.settings.copy(
                    mic = false,
                    muted = false,
                    takeover = if (current.inUse) current.generation else null,
                )
            )
        } else {
            controller.stop()
        }
    }
    val toggleMute: () -> Unit = { controller.onServiceMute() }
    val startPcAudio: () -> Unit = {
        val current = controller.view.value
        if (!current.connected) {
            controller.connect()
        } else {
            val next =
                current.settings.copy(
                    playback = true,
                    takeover = if (current.inUse) current.generation else null,
                )
            lastAttemptedStart = next
            controller.authorize(next)
        }
    }
    val stopPcAudio: () -> Unit = {
        lastAttemptedStart = null
        val current = controller.view.value
        val keepMic = current.settings.mic || current.microphoneRunning
        if (keepMic) {
            controller.authorize(
                current.settings.copy(
                    playback = false,
                    takeover = if (current.inUse) current.generation else null,
                )
            )
        } else {
            controller.stop()
        }
    }
    val firstRun = !ui.paired && !ui.connected && ui.saved.isEmpty()
    BoxWithConstraints(modifier = modifier.fillMaxSize().background(colors.bg.canvas)) {
        val landscape = maxWidth > maxHeight
        val stressed = LocalDensity.current.fontScale > 1f
        if (landscape) {
            Column(
                modifier =
                    Modifier.fillMaxSize()
                        .safeDrawingPadding()
                        .padding(horizontal = GeometryTokens.space.step4)
                        .padding(vertical = GeometryTokens.space.step1)
            ) {
                ConsoleTopBar(
                    ui = ui,
                    landscape = true,
                    onOpenHosts = openHosts,
                    onOpenControlCenter = openControl,
                )
                if (alert != null) {
                    InlineAlertStrip(
                        alert = alert,
                        modifier = Modifier.padding(top = GeometryTokens.space.step1),
                    )
                }
                if (firstRun) {
                    Box(
                        modifier = Modifier.weight(1f).fillMaxWidth(),
                        contentAlignment = Alignment.Center,
                    ) {
                        UnpairedCard(
                            ui = ui,
                            controller = controller,
                            onPairComputer = openHosts,
                            modifier =
                                Modifier.widthIn(max = GeometryTokens.size.unpairedCardMaxWidth)
                                    .fillMaxWidth(),
                        )
                    }
                } else {
                    Row(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .padding(top = GeometryTokens.space.step2),
                        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        MicChannelCard(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = true,
                            fillHeight = true,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
                            modifier = Modifier.weight(1f).fillMaxHeight(),
                        )
                        PcAudioCard(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            compact = true,
                            fillHeight = true,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.weight(1f).fillMaxHeight(),
                        )
                    }
                }
            }
        } else {
            Column(modifier = Modifier.fillMaxSize().safeDrawingPadding()) {
                ConsoleTopBar(
                    ui = ui,
                    landscape = false,
                    onOpenHosts = openHosts,
                    onOpenControlCenter = openControl,
                    modifier = Modifier.padding(horizontal = GeometryTokens.space.step4),
                )
                if (alert != null) {
                    InlineAlertStrip(
                        alert = alert,
                        modifier =
                            Modifier.padding(horizontal = GeometryTokens.space.step4)
                                .padding(bottom = GeometryTokens.space.step2),
                    )
                }
                if (firstRun) {
                    Box(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .padding(horizontal = GeometryTokens.space.step4),
                        contentAlignment = Alignment.Center,
                    ) {
                        UnpairedCard(
                            ui = ui,
                            controller = controller,
                            onPairComputer = openHosts,
                            modifier =
                                Modifier.widthIn(max = GeometryTokens.size.unpairedCardMaxWidth)
                                    .fillMaxWidth(),
                        )
                    }
                } else if (stressed) {
                    Column(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState())
                                .padding(horizontal = GeometryTokens.space.step4),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        MicChannelCard(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = false,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        PcAudioCard(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = false,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        ConsoleFooter(ui = ui, onClick = openDiagnostics)
                    }
                } else {
                    Column(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .padding(horizontal = GeometryTokens.space.step4),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        MicChannelCard(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = true,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
                            modifier = Modifier.weight(0.60f).fillMaxWidth(),
                        )
                        PcAudioCard(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = true,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.weight(0.40f).fillMaxWidth(),
                        )
                    }
                    ConsoleFooter(ui = ui, onClick = openDiagnostics)
                }
            }
        }
    }
    HostPairingSheet(
        visible = sheet == ConsoleSheet.HOST,
        ui = ui,
        controller = controller,
        hapticsEnabled = hapticsEnabled,
        onDismiss = { sheet = null },
    )
    VoiceDspSheet(
        visible = sheet == ConsoleSheet.VOICE,
        ui = ui,
        controller = controller,
        meter = meter,
        hapticsEnabled = hapticsEnabled,
        onDismiss = { sheet = null },
    )
    PcAudioOutputSheet(
        visible = sheet == ConsoleSheet.PC_OUTPUT,
        ui = ui,
        controller = controller,
        onDismiss = { sheet = null },
    )
    ControlCenterSheet(
        visible = sheet == ConsoleSheet.CONTROL,
        ui = ui,
        keepScreenAwake = keepScreenAwake,
        hapticsEnabled = hapticsEnabled,
        onThemeSelected = onThemeSelected,
        onHapticsChange = onHapticsChange,
        onKeepScreenAwakeChange = onKeepScreenAwakeChange,
        onOpenHarness = onOpenHarness,
        startAtDiagnostics = startControlAtDiagnostics,
        onDismiss = {
            sheet = null
            startControlAtDiagnostics = false
        },
    )
}

@Composable
private fun ConsoleTopBar(
    ui: UiState,
    landscape: Boolean,
    onOpenHosts: () -> Unit,
    onOpenControlCenter: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    if (landscape) {
        Row(
            modifier = modifier.fillMaxWidth().height(GeometryTokens.size.hitMin),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                HostCapsule(ui = ui, onClick = onOpenHosts)
            }
            Text(
                text = consoleTelemetrySummary(ui = ui),
                style = TypeTokens.monoLabel,
                color = colors.fg.muted,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1.4f).padding(horizontal = GeometryTokens.space.step2),
            )
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                ControlCenterButton(onClick = onOpenControlCenter)
            }
        }
    } else {
        Row(
            modifier = modifier.fillMaxWidth().height(GeometryTokens.size.topBar),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            HostCapsule(ui = ui, onClick = onOpenHosts, modifier = Modifier.weight(1f))
            ControlCenterButton(onClick = onOpenControlCenter)
        }
    }
}

@Composable
private fun HostCapsule(ui: UiState, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val label = ui.desktop ?: ui.endpoint ?: stringResource(R.string.console_pair_computer)
    val tag =
        hostTransport(ui)?.let {
            stringResource(
                if (it == HostTransport.QUIC) R.string.console_tag_quic
                else R.string.console_tag_usb
            )
        }
    val dotColor =
        when {
            ui.error != null -> colors.status.danger
            ui.state == SessionState.RECONNECTING ||
                ui.pending ||
                ui.pairingName != null ||
                routeFallback(ui) != null -> colors.status.warning
            ui.connected -> colors.status.positive
            else -> colors.fg.muted
        }
    val shape = RoundedCornerShape(GeometryTokens.radius.full)
    val description = stringResource(R.string.host_pill_desc, label)
    Box(
        modifier =
            modifier
                .height(GeometryTokens.size.hitMin)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.CenterStart,
    ) {
        Row(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.size.controlMd)
                    .focusRing(focused, GeometryTokens.radius.full, colors.state.focusRing)
                    .clip(shape)
                    .background(colors.bg.surface)
                    .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
                    .padding(horizontal = GeometryTokens.space.step3),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier =
                    Modifier.size(GeometryTokens.size.statusDot)
                        .clip(CircleShape)
                        .background(dotColor)
            )
            Text(
                text = label,
                style = TypeTokens.action,
                color = colors.fg.primary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (tag != null) {
                Tag(text = tag)
            }
            Icon(
                imageVector = OmamicIcons.CaretDown,
                contentDescription = null,
                modifier = Modifier.size(GeometryTokens.size.iconSm),
                tint = colors.fg.muted,
            )
        }
    }
}

@Composable
private fun ControlCenterButton(onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val description = stringResource(R.string.control_center_desc)
    Box(
        modifier =
            modifier
                .size(GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.full, colors.state.focusRing)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = OmamicIcons.SlidersHorizontal,
            contentDescription = null,
            modifier = Modifier.size(GeometryTokens.size.iconLg),
            tint = colors.fg.primary,
        )
    }
}

@Composable
private fun InlineAlertStrip(alert: ConsoleAlert, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val warning = alert.tone == AlertTone.WARNING
    val contentColor = if (warning) colors.status.warning else colors.status.danger
    val containerColor = if (warning) colors.status.warningSubtle else colors.status.dangerSubtle
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(min = GeometryTokens.size.hitMin)
                .clip(RoundedCornerShape(GeometryTokens.radius.sm))
                .background(containerColor)
                .padding(start = GeometryTokens.space.step3),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = OmamicIcons.Warning,
            contentDescription = null,
            modifier = Modifier.size(GeometryTokens.size.iconMd),
            tint = contentColor,
        )
        Spacer(Modifier.width(GeometryTokens.space.step2))
        Text(
            text = alert.text,
            style = TypeTokens.bodySmall,
            color = contentColor,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        val actionLabel = alert.actionLabel
        val action = alert.onAction
        if (actionLabel != null && action != null) {
            AlertActionButton(label = actionLabel, color = contentColor, onClick = action)
        } else {
            Spacer(Modifier.width(GeometryTokens.space.step3))
        }
    }
}

@Composable
private fun AlertActionButton(label: String, color: Color, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    Box(
        modifier =
            Modifier.height(GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .padding(horizontal = GeometryTokens.space.step3),
        contentAlignment = Alignment.Center,
    ) {
        Text(text = label, style = TypeTokens.action, color = color, maxLines = 1)
    }
}

@Composable
private fun ChannelHeader(
    title: String,
    pillLabel: String,
    pillTone: StatusPillTone,
    showDot: Boolean,
) {
    val colors = LocalThemeColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = TypeTokens.heading,
            color = colors.fg.primary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        StatusPill(label = pillLabel, tone = pillTone, showDot = showDot)
    }
}

@Composable
private fun ConfigStrip(text: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    Column(modifier = modifier.fillMaxWidth()) {
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .height(GeometryTokens.stroke.hairline)
                    .background(colors.border.subtle)
        )
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .heightIn(min = GeometryTokens.size.hitMin)
                    .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                    .clickable(
                        interactionSource = source,
                        indication = null,
                        role = Role.Button,
                        onClick = onClick,
                    ),
            contentAlignment = Alignment.CenterStart,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(vertical = GeometryTokens.space.step2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = text,
                    style = TypeTokens.monoLabel,
                    color = colors.fg.primary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = OmamicIcons.CaretRight,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconSm),
                    tint = colors.fg.muted,
                )
            }
            if (pressed) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
        }
    }
}

@Composable
private fun MicChannelCard(
    ui: UiState,
    mic: MicChannelState,
    meter: MeterController,
    hapticsEnabled: Boolean,
    compact: Boolean,
    fillHeight: Boolean,
    onOpenVoice: () -> Unit,
    onStart: () -> Unit,
    onToggleMute: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val timerActive = ui.settings.mic || ui.microphoneRunning
    val elapsedSeconds = rememberSessionTimer(timerActive)
    val showTimer = timerActive && mic != MicChannelState.OFF
    val clipVisible = mic == MicChannelState.LIVE && meter.clipLatched
    val contentPadding =
        if (compact) {
            PaddingValues(
                horizontal = GeometryTokens.space.step3,
                vertical = GeometryTokens.space.step1,
            )
        } else {
            PaddingValues(GeometryTokens.space.step3)
        }
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding = contentPadding,
    ) {
        ChannelCardBody(
            fillHeight = fillHeight,
            content = {
                ChannelHeader(
                    title = stringResource(R.string.console_mic_title),
                    pillLabel = micPillLabel(mic),
                    pillTone = micPillTone(mic),
                    showDot = mic == MicChannelState.LIVE,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    PeakReadout(
                        provider = meter::readoutDbfs,
                        active = mic == MicChannelState.LIVE,
                        contentDescription = stringResource(R.string.console_peak_desc),
                        modifier = Modifier.weight(1f),
                    )
                    if (showTimer) {
                        Text(
                            text = formatElapsedSeconds(elapsedSeconds),
                            style = TypeTokens.monoValue,
                            color = colors.fg.secondary,
                            maxLines = 1,
                        )
                    }
                    if (clipVisible) {
                        ClipBadge(
                            onClick = {
                                if (hapticsEnabled) view.performDetentHaptic()
                                meter.clearClip()
                            }
                        )
                    }
                }
                LevelScope(
                    historySampleAt = meter::historySampleAt,
                    historyVersion = meter::historyVersion,
                    muted = mic == MicChannelState.MUTED,
                    modifier =
                        if (fillHeight) {
                            Modifier.fillMaxWidth().weight(1f)
                        } else {
                            Modifier.fillMaxWidth().height(GeometryTokens.size.meterHistoryHeight)
                        },
                )
                ConfigStrip(text = micConfigSummary(ui = ui), onClick = onOpenVoice)
            },
            transport = {
                MicTransportPad(
                    state = mic,
                    hapticsEnabled = hapticsEnabled,
                    onStart = onStart,
                    onToggleMute = onToggleMute,
                    onStop = onStop,
                )
            },
        )
    }
}

@Composable
private fun PcAudioCard(
    ui: UiState,
    pc: PcAudioChannelState,
    controller: SessionController,
    hapticsEnabled: Boolean,
    compact: Boolean,
    fillHeight: Boolean,
    onOpenOutput: () -> Unit,
    onStart: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val routes = ui.snapshot?.desktopRoutes
    val effective = routes?.effectiveRoute
    val endpoint = routes?.endpoints?.firstOrNull { it.name == effective }
    val outputLabel =
        when {
            effective == null -> stringResource(R.string.route_output_default)
            endpoint == null -> effective
            endpoint.label.isBlank() -> endpoint.name
            else -> endpoint.label
        }
    val outputSummary = stringResource(R.string.console_source_summary, outputLabel)
    val contentPadding =
        if (compact) {
            PaddingValues(
                horizontal = GeometryTokens.space.step3,
                vertical = GeometryTokens.space.step1,
            )
        } else {
            PaddingValues(GeometryTokens.space.step3)
        }
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding = contentPadding,
    ) {
        ChannelCardBody(
            fillHeight = fillHeight,
            content = {
                ChannelHeader(
                    title = stringResource(R.string.console_pc_audio_title),
                    pillLabel = pcPillLabel(pc),
                    pillTone = pcPillTone(pc),
                    showDot = pc == PcAudioChannelState.LISTENING,
                )
                PrecisionFader(
                    label = stringResource(R.string.pc_audio_volume),
                    value = ui.settings.playbackGain,
                    onValueChange = { value ->
                        val current = controller.view.value
                        controller.edit(
                            current.settings.copy(playbackGain = value.coerceIn(0f, 2f))
                        )
                    },
                    valueFormatter = { value -> "${(value * 100f).roundToInt()}%" },
                    minValue = 0f,
                    maxValue = 2f,
                    defaultValue = 1f,
                    detentValue = 1f,
                    enabled = ui.connected && !ui.audioPending,
                    hapticsEnabled = hapticsEnabled,
                    onValueChangeFinished = { controller.applyGains() },
                    fillColor =
                        if (pc == PcAudioChannelState.LISTENING) colors.accent.primary
                        else colors.border.strong,
                    labelStyle = TypeTokens.bodySmall,
                    labelColor = colors.fg.secondary,
                    modifier = Modifier.fillMaxWidth(),
                )
                ConfigStrip(text = outputSummary, onClick = onOpenOutput)
            },
            transport = {
                PcAudioTransportPad(
                    state = pc,
                    hapticsEnabled = hapticsEnabled,
                    onStart = onStart,
                    onStop = onStop,
                )
            },
        )
    }
}

@Composable
private fun ChannelCardBody(
    fillHeight: Boolean,
    content: @Composable ColumnScope.() -> Unit,
    transport: @Composable () -> Unit,
) {
    Column(
        modifier =
            Modifier.fillMaxWidth().then(if (fillHeight) Modifier.fillMaxSize() else Modifier),
        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
    ) {
        Column(
            modifier =
                Modifier.fillMaxWidth().then(if (fillHeight) Modifier.weight(1f) else Modifier),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
            content = content,
        )
        transport()
    }
}

@Composable
private fun ChannelPad(
    onClick: () -> Unit,
    containerColor: Color,
    borderColor: Color,
    borderWidth: Dp,
    focusRingColor: Color,
    hapticsEnabled: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    Box(
        modifier =
            modifier
                .height(GeometryTokens.size.channelPadHeight)
                .focusRing(focused, GeometryTokens.radius.md, focusRingColor)
                .clip(shape)
                .background(containerColor)
                .border(borderWidth, borderColor, shape)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = {
                        if (hapticsEnabled) view.performDetentHaptic()
                        onClick()
                    },
                ),
        contentAlignment = Alignment.Center,
    ) {
        content()
        if (pressed) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

@Composable
private fun MicTransportPad(
    state: MicChannelState,
    hapticsEnabled: Boolean,
    onStart: () -> Unit,
    onToggleMute: () -> Unit,
    onStop: () -> Unit,
) {
    val colors = LocalThemeColors.current
    when (state) {
        MicChannelState.OFF -> {
            ChannelPad(
                onClick = onStart,
                containerColor = colors.bg.surfaceElevated,
                borderColor = colors.border.default,
                borderWidth = GeometryTokens.stroke.hairline,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.Microphone,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconMd),
                        tint = colors.fg.primary,
                    )
                    Text(
                        text = stringResource(R.string.console_start_mic),
                        style = TypeTokens.action,
                        color = colors.fg.primary,
                        maxLines = 1,
                    )
                }
            }
        }
        MicChannelState.CONNECTING -> {
            ChannelPad(
                onClick = onStop,
                containerColor = colors.bg.surfaceSubtle,
                borderColor = colors.border.strong,
                borderWidth = GeometryTokens.stroke.active,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier =
                        Modifier.fillMaxWidth().padding(horizontal = GeometryTokens.space.step3),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.console_connecting),
                        style = TypeTokens.action,
                        color = colors.fg.primary,
                        maxLines = 1,
                    )
                    Text(
                        text = stringResource(R.string.console_cancel),
                        style = TypeTokens.action,
                        color = colors.fg.secondary,
                        maxLines = 1,
                    )
                }
            }
        }
        MicChannelState.LIVE,
        MicChannelState.MUTED -> {
            val live = state == MicChannelState.LIVE
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            ) {
                ChannelPad(
                    onClick = onToggleMute,
                    containerColor = if (live) colors.accent.primary else colors.bg.surfaceSubtle,
                    borderColor = if (live) Color.Transparent else colors.status.danger,
                    borderWidth =
                        if (live) GeometryTokens.stroke.hairline else GeometryTokens.stroke.active,
                    focusRingColor = if (live) colors.accent.onPrimary else colors.state.focusRing,
                    hapticsEnabled = hapticsEnabled,
                    modifier = Modifier.weight(72f),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector =
                                if (live) OmamicIcons.MicrophoneSlash else OmamicIcons.Microphone,
                            contentDescription = null,
                            modifier = Modifier.size(GeometryTokens.size.iconMd),
                            tint = if (live) colors.accent.onPrimary else colors.status.danger,
                        )
                        Text(
                            text =
                                stringResource(
                                    if (live) R.string.console_mute else R.string.console_unmute
                                ),
                            style = TypeTokens.action,
                            color = if (live) colors.accent.onPrimary else colors.status.danger,
                            maxLines = 1,
                        )
                    }
                }
                ChannelPad(
                    onClick = onStop,
                    containerColor = colors.bg.surfaceElevated,
                    borderColor = colors.border.default,
                    borderWidth = GeometryTokens.stroke.hairline,
                    focusRingColor = colors.state.focusRing,
                    hapticsEnabled = hapticsEnabled,
                    modifier = Modifier.weight(28f),
                ) {
                    Text(
                        text = stringResource(R.string.console_stop),
                        style = TypeTokens.action,
                        color = colors.fg.primary,
                        maxLines = 1,
                        modifier = Modifier.padding(horizontal = GeometryTokens.space.step2),
                    )
                }
            }
        }
    }
}

@Composable
private fun PcAudioTransportPad(
    state: PcAudioChannelState,
    hapticsEnabled: Boolean,
    onStart: () -> Unit,
    onStop: () -> Unit,
) {
    val colors = LocalThemeColors.current
    when (state) {
        PcAudioChannelState.OFF -> {
            ChannelPad(
                onClick = onStart,
                containerColor = colors.bg.surfaceElevated,
                borderColor = colors.border.default,
                borderWidth = GeometryTokens.stroke.hairline,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.Headphones,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconMd),
                        tint = colors.fg.primary,
                    )
                    Text(
                        text = stringResource(R.string.console_start_pc_audio),
                        style = TypeTokens.action,
                        color = colors.fg.primary,
                        maxLines = 1,
                    )
                }
            }
        }
        PcAudioChannelState.CONNECTING -> {
            ChannelPad(
                onClick = onStop,
                containerColor = colors.bg.surfaceSubtle,
                borderColor = colors.border.strong,
                borderWidth = GeometryTokens.stroke.active,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier =
                        Modifier.fillMaxWidth().padding(horizontal = GeometryTokens.space.step3),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.console_connecting),
                        style = TypeTokens.action,
                        color = colors.fg.primary,
                        maxLines = 1,
                    )
                    Text(
                        text = stringResource(R.string.console_cancel),
                        style = TypeTokens.action,
                        color = colors.fg.secondary,
                        maxLines = 1,
                    )
                }
            }
        }
        PcAudioChannelState.LISTENING -> {
            ChannelPad(
                onClick = onStop,
                containerColor = colors.accent.subtle,
                borderColor = colors.accent.primary,
                borderWidth = GeometryTokens.stroke.active,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.SpeakerHigh,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconMd),
                        tint = colors.accent.onSubtle,
                    )
                    Text(
                        text = stringResource(R.string.console_stop_pc_audio),
                        style = TypeTokens.action,
                        color = colors.accent.onSubtle,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

@Composable
private fun UnpairedCard(
    ui: UiState,
    controller: SessionController,
    onPairComputer: () -> Unit,
    modifier: Modifier = Modifier,
) {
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
            if (ui.nearby.isNotEmpty()) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                ) {
                    ui.nearby.forEach { computer ->
                        ListRow(
                            title = computer.name,
                            subline = computer.endpoint,
                            doubleLine = true,
                            sublineMono = true,
                            standalone = true,
                            onClick = { controller.pair(computer) },
                        )
                    }
                }
            } else if (ui.discovering) {
                Text(
                    text = stringResource(R.string.console_discovering),
                    style = TypeTokens.monoMicro,
                    color = colors.fg.muted,
                    textAlign = TextAlign.Center,
                )
            } else {
                Text(
                    text = stringResource(R.string.console_nearby_none),
                    style = TypeTokens.bodySmall,
                    color = colors.fg.secondary,
                    textAlign = TextAlign.Center,
                )
            }
            PrimaryButton(
                text = stringResource(R.string.console_pair_computer),
                onClick = onPairComputer,
                fillWidth = true,
            )
        }
    }
}

@Composable
private fun ConsoleFooter(ui: UiState, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val description = stringResource(R.string.console_open_diagnostics)
    Box(
        modifier =
            Modifier.fillMaxWidth()
                .heightIn(min = GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        TelemetryFooter(
            segments = consoleTelemetrySegments(ui = ui),
            modifier =
                Modifier.padding(
                    horizontal = GeometryTokens.space.step4,
                    vertical = GeometryTokens.space.step1,
                ),
        )
    }
}

@Composable
private fun consoleTelemetrySummary(ui: UiState): String =
    consoleTelemetrySegments(ui = ui).joinToString(" · ")

@Composable
private fun consoleTelemetrySegments(ui: UiState): List<String> {
    val snapshot = ui.snapshot
    val audio = snapshot?.audio
    if (snapshot?.rttMs == null) {
        if (ui.connected) {
            return listOf(stringResource(R.string.console_telemetry_ready), hostLinkLabel(ui))
        }
        return listOf(stringResource(R.string.console_telemetry_ready))
    }
    val rtt = String.format(Locale.US, "%.1f", snapshot.rttMs)
    val rate =
        when {
            ui.microphoneRunning -> audio?.inputRate
            ui.listeningRunning -> audio?.outputRate
            else -> audio?.inputRate ?: audio?.outputRate
        }?.let { stringResource(R.string.console_telemetry_khz, it / 1000) }
            ?: stringResource(R.string.console_telemetry_unknown)
    val drops = (snapshot.captureDrops) + (snapshot.transportDrops ?: 0uL)
    return listOf(
        stringResource(R.string.console_telemetry_rtt, rtt),
        rate,
        stringResource(R.string.console_telemetry_drops, drops.toString()),
    )
}

@Composable
private fun hostLinkLabel(ui: UiState): String =
    stringResource(
        when {
            ui.link == audio.omamic.native.Link.WIFI -> R.string.route_link_wifi
            ui.link == audio.omamic.native.Link.USB ||
                ui.link == audio.omamic.native.Link.TETHERED ||
                ui.selectedOnUsb -> R.string.route_link_usb
            else -> R.string.route_link_none
        }
    )

@Composable
private fun micConfigSummary(ui: UiState): String {
    val draft = ui.voiceDraft
    val suppression = draft?.suppression ?: Suppression.NONE
    val denoiser =
        if (suppression == Suppression.NONE) {
            stringResource(R.string.console_mic_raw)
        } else {
            suppressionLabel(suppression)
        }
    val eq =
        stringResource(if (eqIsFlat(draft)) R.string.voice_eq_flat else R.string.voice_eq_custom)
    val source =
        if (ui.settings.source == 0) {
            stringResource(R.string.signal_mic_auto)
        } else {
            captureSourceLabel(ui.settings.source)
        }
    return "$denoiser · ${stringResource(R.string.console_eq_summary, eq)} · $source"
}

@Composable
private fun micPillLabel(state: MicChannelState): String =
    stringResource(
        when (state) {
            MicChannelState.OFF -> R.string.console_off
            MicChannelState.CONNECTING -> R.string.console_status_connecting
            MicChannelState.LIVE -> R.string.console_status_live
            MicChannelState.MUTED -> R.string.console_status_muted
        }
    )

private fun micPillTone(state: MicChannelState): StatusPillTone =
    when (state) {
        MicChannelState.OFF -> StatusPillTone.NEUTRAL
        MicChannelState.CONNECTING -> StatusPillTone.WARNING
        MicChannelState.LIVE -> StatusPillTone.POSITIVE
        MicChannelState.MUTED -> StatusPillTone.DANGER
    }

@Composable
private fun pcPillLabel(state: PcAudioChannelState): String =
    stringResource(
        when (state) {
            PcAudioChannelState.OFF -> R.string.console_off
            PcAudioChannelState.CONNECTING -> R.string.console_status_connecting
            PcAudioChannelState.LISTENING -> R.string.console_status_listening
        }
    )

private fun pcPillTone(state: PcAudioChannelState): StatusPillTone =
    when (state) {
        PcAudioChannelState.OFF -> StatusPillTone.NEUTRAL
        PcAudioChannelState.CONNECTING -> StatusPillTone.WARNING
        PcAudioChannelState.LISTENING -> StatusPillTone.POSITIVE
    }

@Composable
private fun PeakReadout(
    provider: () -> Float,
    active: Boolean,
    contentDescription: String,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val density = LocalDensity.current
    val textMeasurer = rememberTextMeasurer()
    val valueStyle = TypeTokens.monoHero
    val unitStyle = TypeTokens.monoMicro
    val sample =
        remember(textMeasurer, density.fontScale) {
            textMeasurer.measure(AnnotatedString("-88.8"), valueStyle)
        }
    val unitText = stringResource(R.string.console_dbfs)
    val unitLayout =
        remember(textMeasurer, density.fontScale, unitText) {
            textMeasurer.measure(AnnotatedString(unitText), unitStyle)
        }
    val placeholder = stringResource(R.string.console_peak_placeholder)
    val height = with(density) { maxOf(sample.size.height, unitLayout.size.height).toDp() }
    Canvas(
        modifier =
            modifier.fillMaxWidth().height(height).semantics {
                this.contentDescription = contentDescription
            }
    ) {
        val db = if (active) provider() else null
        val valueText = if (db == null) placeholder else formatDbfs(db)
        val valueLayout = textMeasurer.measure(AnnotatedString(valueText), valueStyle)
        val slotWidth = maxOf(sample.size.width.toFloat(), valueLayout.size.width.toFloat())
        val valueX = slotWidth - valueLayout.size.width
        val baseline = valueLayout.firstBaseline
        drawText(
            textLayoutResult = valueLayout,
            color = colors.fg.primary,
            topLeft = Offset(valueX, 0f),
        )
        val gap = GeometryTokens.space.step2.toPx()
        drawText(
            textLayoutResult = unitLayout,
            color = colors.fg.muted,
            topLeft = Offset(slotWidth + gap, baseline - unitLayout.firstBaseline),
        )
    }
}

@Composable
private fun ClipBadge(onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val description = stringResource(R.string.clip_desc)
    Box(
        modifier =
            Modifier.height(GeometryTokens.size.hitMin)
                .widthIn(min = GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.clip(RoundedCornerShape(GeometryTokens.radius.xs))
                    .background(colors.status.dangerSubtle)
                    .padding(
                        horizontal = GeometryTokens.space.step2,
                        vertical = GeometryTokens.space.step1,
                    )
        ) {
            Text(
                text = stringResource(R.string.console_clip),
                style = TypeTokens.monoMicro,
                color = colors.status.danger,
            )
        }
    }
}

@Composable
private fun rememberSessionTimer(active: Boolean): Long {
    var elapsedSeconds by remember { mutableLongStateOf(0L) }
    LaunchedEffect(active) {
        if (!active) {
            elapsedSeconds = 0L
            return@LaunchedEffect
        }
        val start = SystemClock.elapsedRealtime()
        while (true) {
            elapsedSeconds = (SystemClock.elapsedRealtime() - start) / 1000L
            delay(1000)
        }
    }
    return elapsedSeconds
}

private fun formatElapsedSeconds(seconds: Long): String =
    String.format(
        Locale.US,
        "%02d:%02d:%02d",
        seconds / 3600L,
        (seconds % 3600L) / 60L,
        seconds % 60L,
    )

@Composable
private fun consoleAlert(
    ui: UiState,
    micPermissionGranted: Boolean,
    micPermanentlyDenied: Boolean,
    onRequestMicPermission: () -> Unit,
    onOpenAppSettings: () -> Unit,
    onOpenHosts: () -> Unit,
    controller: SessionController,
    takeoverSettings: Settings?,
): ConsoleAlert? {
    val host = ui.desktop ?: ui.endpoint ?: ""
    if (!micPermissionGranted && (ui.paired || ui.connected)) {
        return ConsoleAlert(
            text = stringResource(R.string.console_alert_permission),
            tone = AlertTone.WARNING,
            actionLabel =
                stringResource(
                    if (micPermanentlyDenied) R.string.action_open_settings
                    else R.string.action_allow
                ),
            onAction = if (micPermanentlyDenied) onOpenAppSettings else onRequestMicPermission,
        )
    }
    if (ui.state == SessionState.RECONNECTING) {
        val text =
            if (host.isNotBlank()) {
                stringResource(R.string.console_alert_reconnecting, host)
            } else {
                stringResource(R.string.console_alert_reconnecting_generic)
            }
        return ConsoleAlert(text = text, tone = AlertTone.WARNING)
    }
    val routeFailure = routeFallback(ui)
    if (routeFailure != null) {
        return ConsoleAlert(text = failureAlertText(routeFailure, host), tone = AlertTone.WARNING)
    }
    val failure = ui.error
    if (failure != null && failure !is Failure.NoDesktopSelected) {
        val action: Pair<String, () -> Unit>? =
            when (failure) {
                is Failure.InUse ->
                    stringResource(R.string.action_take_over) to
                        {
                            controller.authorize(
                                (takeoverSettings ?: ui.settings).copy(takeover = ui.generation)
                            )
                        }
                is Failure.ConnectTimeout,
                is Failure.ControlTimeout,
                is Failure.Moved,
                is Failure.DesktopUnavailable,
                is Failure.UnexpectedReply,
                is Failure.ComputerRefused,
                is Failure.LocalStorageFailed ->
                    stringResource(R.string.action_retry) to { controller.connect() }
                is Failure.Revoked,
                is Failure.IdentityChanged -> stringResource(R.string.action_hosts) to onOpenHosts
                else -> null
            }
        return ConsoleAlert(
            text = failureAlertText(failure, host),
            tone = AlertTone.DANGER,
            actionLabel = action?.first,
            onAction = action?.second,
        )
    }
    if (ui.messageKind == audio.omamic.NoteKind.ERROR_TEXT && ui.message != null) {
        return ConsoleAlert(
            text = stringResource(R.string.console_alert_identity_unavailable),
            tone = AlertTone.DANGER,
            actionLabel = stringResource(R.string.action_retry),
            onAction = { controller.retryIdentityLoad() },
        )
    }
    return null
}

@Composable
private fun failureAlertText(failure: Failure, host: String): String {
    val fallbackHost = host.ifBlank { stringResource(R.string.failure_host_fallback) }
    return when (failure) {
        is Failure.ConnectTimeout,
        is Failure.ControlTimeout,
        is Failure.DesktopUnavailable ->
            stringResource(R.string.console_alert_cant_reach, fallbackHost)
        is Failure.Revoked -> stringResource(R.string.console_alert_removed, fallbackHost)
        is Failure.IdentityChanged -> stringResource(R.string.console_alert_identity_changed)
        is Failure.ProtocolMismatch -> stringResource(R.string.console_alert_version_mismatch)
        is Failure.Moved -> stringResource(R.string.console_alert_network_changed)
        is Failure.InUse -> stringResource(R.string.console_alert_in_use)
        is Failure.ComputerRefused -> stringResource(R.string.console_alert_computer_refused)
        is Failure.UnexpectedReply -> stringResource(R.string.console_alert_unexpected_response)
        is Failure.AudioUnavailable -> stringResource(R.string.console_alert_audio_unavailable)
        is Failure.AudioFault ->
            stringResource(
                if (failure.stream == "mic") R.string.console_alert_audio_fault_mic
                else R.string.console_alert_audio_fault_playback
            )
        is Failure.DesktopStorageFailed -> stringResource(R.string.console_alert_storage_failed)
        is Failure.LocalStorageFailed -> stringResource(R.string.console_alert_local_storage_failed)
        is Failure.PairingRejected,
        is Failure.PairingTimedOut,
        is Failure.PairingFailed -> stringResource(R.string.console_alert_pairing_failed)
        is Failure.EngineClosed,
        is Failure.EngineBusy,
        is Failure.Internal -> stringResource(R.string.console_alert_engine_error)
        else -> stringResource(R.string.console_alert_default)
    }
}

private fun formatDbfs(value: Float): String = String.format(Locale.US, "%.1f", value)
