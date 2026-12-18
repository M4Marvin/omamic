package audio.omamic.ui.console

import android.os.SystemClock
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
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.text.BasicText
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import audio.omamic.R
import audio.omamic.SessionController
import audio.omamic.SessionState
import audio.omamic.Settings
import audio.omamic.UiState
import audio.omamic.design.components.ListRow
import audio.omamic.design.components.OmamicBrandLockup
import audio.omamic.design.components.PrimaryButton
import audio.omamic.design.components.SurfaceCard
import audio.omamic.design.components.audio.LevelScope
import audio.omamic.design.components.audio.METER_MIN_DBFS
import audio.omamic.design.components.audio.PrecisionFader
import audio.omamic.design.components.audio.performConfirmHaptic
import audio.omamic.design.components.audio.performDetentHaptic
import audio.omamic.design.components.audio.performMuteHaptic
import audio.omamic.design.components.focusRing
import audio.omamic.design.icons.OmamicIcons
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.GeometryTokens
import audio.omamic.design.tokens.MotionTokens
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.native.Failure
import audio.omamic.ui.sheets.ControlCenterSheet
import audio.omamic.ui.sheets.HostPairingSheet
import audio.omamic.ui.sheets.PcAudioOutputSheet
import audio.omamic.ui.sheets.VoiceDspSheet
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
    val audioEnabled = isConsoleAudioEnabled(ui)
    val meter =
        rememberMeterController(
            controller = controller,
            active = audioEnabled && ui.microphoneRunning && !ui.settings.muted,
        )
    val mic = micState(ui)
    val pc = pcAudioState(ui)
    val firstRun = !ui.paired && !ui.connected && ui.saved.isEmpty()
    val showOfflineBar = !firstRun && !ui.connected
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
            offlineBarVisible = showOfflineBar,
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
                delay(MotionTokens.clockTickMillis)
                controller.refreshReadings()
            }
        }
    }
    val startMic: () -> Unit = {
        val current = controller.view.value
        if (!current.paired) {
            openHosts()
        } else {
            val next = current.settings.copy(mic = true, muted = false, takeover = null)
            lastAttemptedStart = next
            controller.start(mic = true, playback = current.settings.playback, takeover = null)
        }
    }
    val stopMic: () -> Unit = {
        lastAttemptedStart = null
        val current = controller.view.value
        val keepPcAudio = current.settings.playback || current.listeningRunning
        if (keepPcAudio) {
            controller.start(
                mic = false,
                playback = true,
                takeover = if (current.inUse) current.generation else null,
            )
        } else {
            controller.stop()
        }
    }
    val toggleMute: () -> Unit = { controller.onServiceMute() }
    val startPcAudio: () -> Unit = {
        val current = controller.view.value
        if (!current.paired) {
            openHosts()
        } else {
            val takeover = if (current.inUse) current.generation else null
            lastAttemptedStart = current.settings.copy(playback = true, takeover = takeover)
            controller.start(mic = current.settings.mic, playback = true, takeover = takeover)
        }
    }
    val stopPcAudio: () -> Unit = {
        lastAttemptedStart = null
        val current = controller.view.value
        val keepMic = current.settings.mic || current.microphoneRunning
        if (keepMic) {
            controller.start(
                mic = true,
                playback = false,
                takeover = if (current.inUse) current.generation else null,
            )
        } else {
            controller.stop()
        }
    }
    BoxWithConstraints(modifier = modifier.fillMaxSize().background(colors.bg.canvas)) {
        val landscape = maxWidth > maxHeight
        val fontScale = LocalDensity.current.fontScale
        val stressed = fontScale > 1f
        val offlineBarHeight =
            if (showOfflineBar) GeometryTokens.size.hitMin + GeometryTokens.space.step2
            else GeometryTokens.radius.none
        val alertHeight =
            if (alert != null) GeometryTokens.size.hitMin + GeometryTokens.space.step2
            else GeometryTokens.radius.none
        if (landscape) {
            val minLandscapeHeight =
                GeometryTokens.size.hitMin +
                    GeometryTokens.space.step1 * 2 +
                    GeometryTokens.space.step2 +
                    GeometryTokens.space.step2 * 2 +
                    GeometryTokens.space.step2 * 4 +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.meterScopeCompactHeight +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.transportPadHeight +
                    offlineBarHeight +
                    alertHeight
            val landscapeScroll = stressed || maxHeight < minLandscapeHeight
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
                    onOpenDiagnostics = openDiagnostics,
                    onOpenControlCenter = openControl,
                )
                if (showOfflineBar) {
                    OfflineLinkBar(
                        ui = ui,
                        compact = true,
                        onReconnect = { controller.connect() },
                        onOpenHosts = openHosts,
                        modifier = Modifier.padding(top = GeometryTokens.space.step1),
                    )
                }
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
                } else if (landscapeScroll) {
                    Box(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState())
                                .padding(top = GeometryTokens.space.step2)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement =
                                Arrangement.spacedBy(GeometryTokens.space.step3),
                            verticalAlignment = Alignment.Top,
                        ) {
                            MicConsoleDeck(
                                ui = ui,
                                mic = mic,
                                meter = meter,
                                hapticsEnabled = hapticsEnabled,
                                compact = true,
                                fillHeight = false,
                                stressed = stressed,
                                onOpenVoice = openVoice,
                                onStart = startMic,
                                onToggleMute = toggleMute,
                                onStop = stopMic,
                                modifier = Modifier.weight(0.56f),
                            )
                            PcAudioDeck(
                                ui = ui,
                                pc = pc,
                                controller = controller,
                                hapticsEnabled = hapticsEnabled,
                                fillHeight = false,
                                onOpenOutput = openPcOutput,
                                onStart = startPcAudio,
                                onStop = stopPcAudio,
                                modifier = Modifier.weight(0.44f),
                            )
                        }
                    }
                } else {
                    Row(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .padding(top = GeometryTokens.space.step2),
                        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        MicConsoleDeck(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = true,
                            fillHeight = true,
                            stressed = stressed,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
                            modifier = Modifier.weight(0.56f).fillMaxHeight(),
                        )
                        PcAudioDeck(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            fillHeight = true,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.weight(0.44f).fillMaxHeight(),
                        )
                    }
                }
            }
        } else {
            val minPortraitHeight =
                GeometryTokens.size.topBar +
                    GeometryTokens.space.step2 * 2 +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.space.step1 +
                    GeometryTokens.size.controlMd +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.space.step3 +
                    GeometryTokens.space.step3 * 2 +
                    GeometryTokens.space.step3 * 4 +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.meterScopeMinHeight +
                    GeometryTokens.size.hitMin +
                    GeometryTokens.size.controlHero +
                    GeometryTokens.size.hitMin +
                    offlineBarHeight +
                    alertHeight
            val portraitScroll = stressed || maxHeight < minPortraitHeight
            Column(modifier = Modifier.fillMaxSize().safeDrawingPadding()) {
                ConsoleTopBar(
                    ui = ui,
                    landscape = false,
                    onOpenHosts = openHosts,
                    onOpenDiagnostics = openDiagnostics,
                    onOpenControlCenter = openControl,
                    modifier = Modifier.padding(horizontal = GeometryTokens.space.step4),
                )
                if (showOfflineBar) {
                    OfflineLinkBar(
                        ui = ui,
                        compact = false,
                        onReconnect = { controller.connect() },
                        onOpenHosts = openHosts,
                        modifier =
                            Modifier.padding(horizontal = GeometryTokens.space.step4)
                                .padding(bottom = GeometryTokens.space.step2),
                    )
                }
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
                } else if (portraitScroll) {
                    Column(
                        modifier =
                            Modifier.weight(1f)
                                .fillMaxWidth()
                                .verticalScroll(rememberScrollState())
                                .padding(horizontal = GeometryTokens.space.step4),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step3),
                    ) {
                        PcAudioStrip(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            stressed = stressed,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        MicConsoleDeck(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = false,
                            stressed = stressed,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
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
                        PcAudioStrip(
                            ui = ui,
                            pc = pc,
                            controller = controller,
                            hapticsEnabled = hapticsEnabled,
                            stressed = stressed,
                            onOpenOutput = openPcOutput,
                            onStart = startPcAudio,
                            onStop = stopPcAudio,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        MicConsoleDeck(
                            ui = ui,
                            mic = mic,
                            meter = meter,
                            hapticsEnabled = hapticsEnabled,
                            compact = false,
                            fillHeight = true,
                            stressed = stressed,
                            onOpenVoice = openVoice,
                            onStart = startMic,
                            onToggleMute = toggleMute,
                            onStop = stopMic,
                            modifier = Modifier.weight(1f).fillMaxWidth(),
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
    onOpenDiagnostics: () -> Unit,
    onOpenControlCenter: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val mic = micState(ui)
    val barAccentColor =
        when {
            mic == MicChannelState.MUTED -> colors.status.danger
            mic == MicChannelState.LIVE || ui.connected -> colors.accent.primary
            else -> colors.fg.muted
        }
    val ringColor = if (ui.connected) colors.fg.primary else colors.fg.muted
    val wordmarkColor = if (ui.connected) colors.fg.primary else colors.fg.secondary
    if (landscape) {
        val telemetrySource = remember { MutableInteractionSource() }
        val telemetryFocused by telemetrySource.collectIsFocusedAsState()
        val diagDescription = stringResource(R.string.console_open_diagnostics)
        val status = consoleStatusPresentation(ui = ui)
        val statusText = status.segments.joinToString(" · ")
        val statusColor = if (status.isWarning) colors.status.warning else colors.fg.muted
        BoxWithConstraints(modifier = modifier.fillMaxWidth().height(GeometryTokens.size.hitMin)) {
            val hostMaxWidth = maxWidth / 3
            Row(
                modifier = Modifier.fillMaxSize(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OmamicBrandLockup(
                    markSize = GeometryTokens.size.brandMarkSm,
                    ringColor = ringColor,
                    barAccentColor = barAccentColor,
                    wordmarkColor = wordmarkColor,
                )
                Box(
                    modifier =
                        Modifier.weight(1f)
                            .height(GeometryTokens.size.hitMin)
                            .focusRing(
                                telemetryFocused,
                                GeometryTokens.radius.sm,
                                colors.state.focusRing,
                            )
                            .clickable(
                                interactionSource = telemetrySource,
                                indication = null,
                                role = Role.Button,
                                onClick = onOpenDiagnostics,
                            )
                            .padding(horizontal = GeometryTokens.space.step2)
                            .semantics { contentDescription = diagDescription },
                    contentAlignment = Alignment.Center,
                ) {
                    if (statusText.isNotEmpty()) {
                        Text(
                            text = statusText,
                            style = TypeTokens.monoLabel,
                            color = statusColor,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                HostCapsule(
                    ui = ui,
                    onClick = onOpenHosts,
                    modifier = Modifier.widthIn(max = hostMaxWidth),
                )
                ControlCenterButton(onClick = onOpenControlCenter)
            }
        }
    } else {
        Row(
            modifier = modifier.fillMaxWidth().height(GeometryTokens.size.topBar),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OmamicBrandLockup(
                markSize = GeometryTokens.size.brandMarkSm,
                ringColor = ringColor,
                barAccentColor = barAccentColor,
                wordmarkColor = wordmarkColor,
            )
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                HostCapsule(ui = ui, onClick = onOpenHosts)
            }
            ControlCenterButton(onClick = onOpenControlCenter)
        }
    }
}

@Composable
private fun HostCapsule(ui: UiState, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val label = ui.desktop ?: ui.endpoint ?: stringResource(R.string.console_pair_pc)
    val showUsbIcon = hostTransport(ui) == HostTransport.USB
    val dotColor =
        when {
            ui.revoked || ui.error != null -> colors.status.danger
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
        contentAlignment = Alignment.CenterEnd,
    ) {
        Row(
            modifier =
                Modifier.height(GeometryTokens.size.controlMd)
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
                modifier = Modifier.weight(1f, fill = false),
            )
            if (showUsbIcon) {
                Icon(
                    imageVector = OmamicIcons.Usb,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconSm),
                    tint = colors.fg.muted,
                )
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
private fun OfflineLinkBar(
    ui: UiState,
    compact: Boolean,
    onReconnect: () -> Unit,
    onOpenHosts: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val linking = ui.pending || ui.state == SessionState.RECONNECTING
    val host =
        (ui.desktop ?: ui.endpoint).orEmpty().ifBlank {
            stringResource(R.string.failure_host_fallback)
        }
    val chooseHost = !ui.paired || ui.revoked
    val linkFailure = if (!chooseHost) ui.error?.takeIf(::isOfflineLinkFailure) else null
    val dotColor =
        when {
            ui.revoked || linkFailure != null -> colors.status.danger
            linking -> colors.status.warning
            else -> colors.fg.muted
        }
    val title =
        when {
            !ui.paired -> stringResource(R.string.console_offline_no_pc)
            linkFailure != null -> failureAlertText(linkFailure, host)
            linking -> stringResource(R.string.console_offline_connecting, host)
            else -> stringResource(R.string.console_offline_host_title, host)
        }
    val titleColor = if (linkFailure != null) colors.status.danger else colors.fg.primary
    val hint =
        if (!compact && ui.paired && !linking && !ui.revoked && linkFailure == null) {
            stringResource(R.string.console_offline_hint)
        } else {
            null
        }
    val actionLabel =
        stringResource(
            when {
                chooseHost -> R.string.action_select_pc
                linkFailure != null -> R.string.action_retry
                else -> R.string.action_reconnect
            }
        )
    val actionEnabled = chooseHost || linkFailure != null || !linking
    val onAction = if (chooseHost) onOpenHosts else onReconnect
    SurfaceCard(
        modifier = modifier.fillMaxWidth(),
        cornerRadius = GeometryTokens.radius.md,
        contentPadding =
            PaddingValues(
                start = GeometryTokens.space.step3,
                top = GeometryTokens.space.step1,
                end = GeometryTokens.space.step2,
                bottom = GeometryTokens.space.step1,
            ),
        containerColor = colors.bg.surfaceSubtle,
        borderColor = colors.border.subtle,
        borderWidth = GeometryTokens.stroke.hairline,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = GeometryTokens.size.controlMd),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier =
                    Modifier.size(GeometryTokens.size.statusDot)
                        .clip(CircleShape)
                        .background(dotColor)
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = TypeTokens.bodySmall,
                    color = titleColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (hint != null) {
                    Text(
                        text = hint,
                        style = TypeTokens.monoMicro,
                        color = colors.fg.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            OfflineBarActionButton(label = actionLabel, enabled = actionEnabled, onClick = onAction)
        }
    }
}

@Composable
private fun OfflineBarActionButton(label: String, enabled: Boolean, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val containerColor =
        if (enabled) colors.bg.surfaceElevated else colors.component.disabledContainer
    val borderColor = if (enabled) colors.border.default else colors.border.subtle
    val textColor = if (enabled) colors.fg.primary else colors.component.disabledForeground
    Box(
        modifier =
            Modifier.heightIn(min = GeometryTokens.size.hitMin)
                .clickable(
                    enabled = enabled,
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.height(GeometryTokens.size.controlSm)
                    .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                    .clip(shape)
                    .background(containerColor)
                    .border(GeometryTokens.stroke.hairline, borderColor, shape)
                    .padding(horizontal = GeometryTokens.space.step3),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = label,
                style = TypeTokens.monoLabel,
                color = textColor,
                maxLines = 1,
                softWrap = false,
            )
            if (enabled && pressed) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
        }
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
private fun PcAudioStrip(
    ui: UiState,
    pc: PcAudioChannelState,
    controller: SessionController,
    hapticsEnabled: Boolean,
    stressed: Boolean,
    onOpenOutput: () -> Unit,
    onStart: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val audioEnabled = isConsoleAudioEnabled(ui)
    val faderEnabled = audioEnabled && !ui.audioPending
    val outputLabel = pcAudioOutputLabel(ui)
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding =
            PaddingValues(
                horizontal = GeometryTokens.space.step3,
                vertical = GeometryTokens.space.step2,
            ),
        containerColor = colors.bg.surface,
        borderColor = colors.border.subtle,
        borderWidth = GeometryTokens.stroke.hairline,
    ) {
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .alpha(if (audioEnabled) 1f else GeometryTokens.offlineDeckAlpha),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            if (stressed) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.console_pc_audio_title),
                        style = TypeTokens.heading,
                        color = colors.fg.primary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    PcStripTogglePad(
                        state = pc,
                        enabled = audioEnabled,
                        hapticsEnabled = hapticsEnabled,
                        onStart = onStart,
                        onStop = onStop,
                    )
                }
                SourcePatchChip(
                    label = outputLabel,
                    enabled = audioEnabled,
                    onClick = onOpenOutput,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.console_pc_audio_title),
                        style = TypeTokens.heading,
                        color = colors.fg.primary,
                        maxLines = 1,
                        softWrap = false,
                    )
                    SourcePatchChip(
                        label = outputLabel,
                        enabled = audioEnabled,
                        onClick = onOpenOutput,
                        modifier = Modifier.weight(1f),
                    )
                    PcStripTogglePad(
                        state = pc,
                        enabled = audioEnabled,
                        hapticsEnabled = hapticsEnabled,
                        onStart = onStart,
                        onStop = onStop,
                    )
                }
            }
            PrecisionFader(
                label = stringResource(R.string.pc_audio_volume),
                value = ui.settings.playbackGain,
                onValueChange = { value ->
                    val current = controller.view.value
                    controller.edit(current.settings.copy(playbackGain = value.coerceIn(0f, 2f)))
                },
                valueFormatter = { value -> "${(value * 100f).roundToInt()}%" },
                minValue = 0f,
                maxValue = 2f,
                defaultValue = 1f,
                detentValue = 1f,
                enabled = faderEnabled,
                hapticsEnabled = hapticsEnabled,
                onValueChangeFinished = { controller.applyGains() },
                fillColor =
                    if (audioEnabled && pc == PcAudioChannelState.LISTENING) colors.accent.primary
                    else colors.border.strong,
                labelStyle = TypeTokens.bodySmall,
                labelColor = colors.fg.secondary,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun PcAudioDeck(
    ui: UiState,
    pc: PcAudioChannelState,
    controller: SessionController,
    hapticsEnabled: Boolean,
    fillHeight: Boolean,
    onOpenOutput: () -> Unit,
    onStart: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val audioEnabled = isConsoleAudioEnabled(ui)
    val linking = ui.pending || ui.state == SessionState.RECONNECTING
    val faderEnabled = audioEnabled && !ui.audioPending
    val outputLabel = pcAudioOutputLabel(ui)
    val gainPercent = "${(ui.settings.playbackGain * 100f).roundToInt()}%"
    val statusColor =
        when {
            !audioEnabled -> if (linking) colors.status.warning else colors.fg.muted
            pc == PcAudioChannelState.OFF -> colors.fg.muted
            pc == PcAudioChannelState.CONNECTING -> colors.status.warning
            else -> colors.accent.primary
        }
    val statusLabel =
        stringResource(
            when {
                !audioEnabled ->
                    if (linking) R.string.console_status_linking
                    else R.string.console_status_offline
                pc == PcAudioChannelState.OFF -> R.string.console_off
                pc == PcAudioChannelState.CONNECTING -> R.string.console_status_connecting
                else -> R.string.console_status_listening
            }
        )
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding =
            PaddingValues(
                horizontal = GeometryTokens.space.step3,
                vertical = GeometryTokens.space.step2,
            ),
        containerColor = colors.bg.surface,
        borderColor =
            if (audioEnabled && pc == PcAudioChannelState.LISTENING) colors.accent.primary
            else colors.border.subtle,
        borderWidth = GeometryTokens.stroke.hairline,
    ) {
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .then(if (fillHeight) Modifier.fillMaxSize() else Modifier)
                    .alpha(if (audioEnabled) 1f else GeometryTokens.offlineDeckAlpha),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        ) {
            Column(
                modifier =
                    Modifier.fillMaxWidth().then(if (fillHeight) Modifier.weight(1f) else Modifier),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    ) {
                        Text(
                            text = stringResource(R.string.console_pc_eyebrow),
                            style = TypeTokens.monoMicro,
                            color = colors.fg.muted,
                            maxLines = 1,
                        )
                        Row(
                            horizontalArrangement =
                                Arrangement.spacedBy(GeometryTokens.space.step2),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier =
                                    Modifier.size(GeometryTokens.size.statusDot)
                                        .clip(CircleShape)
                                        .background(statusColor)
                            )
                            Text(
                                text = statusLabel,
                                style = TypeTokens.monoLabel,
                                color = statusColor,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Text(
                        text = gainPercent,
                        style = TypeTokens.monoMetric,
                        color =
                            if (audioEnabled) colors.fg.primary
                            else colors.component.disabledForeground,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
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
                    enabled = faderEnabled,
                    hapticsEnabled = hapticsEnabled,
                    onValueChangeFinished = { controller.applyGains() },
                    fillColor =
                        if (audioEnabled && pc == PcAudioChannelState.LISTENING) {
                            colors.accent.primary
                        } else {
                            colors.border.strong
                        },
                    labelStyle = TypeTokens.bodySmall,
                    labelColor = colors.fg.secondary,
                    showValue = false,
                    modifier = Modifier.fillMaxWidth(),
                )
                SourcePatchChip(
                    label = outputLabel,
                    enabled = audioEnabled,
                    onClick = onOpenOutput,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            PcAudioDeckPad(
                state = pc,
                enabled = audioEnabled,
                hapticsEnabled = hapticsEnabled,
                onStart = onStart,
                onStop = onStop,
            )
        }
    }
}

@Composable
private fun SourcePatchChip(
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.full)
    val description = stringResource(R.string.console_source_summary, label)
    val containerColor =
        if (enabled) colors.bg.surfaceSubtle else colors.component.disabledContainer
    val textColor = if (enabled) colors.fg.primary else colors.component.disabledForeground
    val iconColor = if (enabled) colors.fg.muted else colors.component.disabledForeground
    Box(
        modifier =
            modifier
                .heightIn(min = GeometryTokens.size.hitMin)
                .clickable(
                    enabled = enabled,
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.CenterStart,
    ) {
        Box(
            modifier =
                Modifier.fillMaxWidth()
                    .heightIn(min = GeometryTokens.size.patchPillHeight)
                    .focusRing(focused, GeometryTokens.radius.full, colors.state.focusRing)
                    .clip(shape)
                    .background(containerColor)
                    .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
                    .padding(
                        horizontal = GeometryTokens.space.step2,
                        vertical = GeometryTokens.space.step1,
                    )
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = label,
                    style = TypeTokens.monoLabel,
                    color = textColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = OmamicIcons.CaretRight,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconSm),
                    tint = iconColor,
                )
            }
            if (enabled && pressed) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
        }
    }
}

@Composable
private fun PcStripTogglePad(
    state: PcAudioChannelState,
    enabled: Boolean,
    hapticsEnabled: Boolean,
    onStart: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    val (containerColor, borderColor, borderWidth) =
        when {
            !enabled ->
                Triple(
                    colors.component.disabledContainer,
                    colors.border.subtle,
                    GeometryTokens.stroke.hairline,
                )
            state == PcAudioChannelState.OFF ->
                Triple(
                    colors.bg.surfaceElevated,
                    colors.border.default,
                    GeometryTokens.stroke.hairline,
                )
            state == PcAudioChannelState.CONNECTING ->
                Triple(colors.bg.surfaceSubtle, colors.border.strong, GeometryTokens.stroke.active)
            else ->
                Triple(colors.accent.subtle, colors.accent.primary, GeometryTokens.stroke.active)
        }
    val contentColor =
        when {
            !enabled -> colors.component.disabledForeground
            state == PcAudioChannelState.OFF -> colors.fg.primary
            state == PcAudioChannelState.CONNECTING -> colors.fg.secondary
            else -> colors.accent.onSubtle
        }
    val label =
        stringResource(
            when {
                !enabled -> R.string.console_pc_listen
                state == PcAudioChannelState.OFF -> R.string.console_pc_listen
                state == PcAudioChannelState.CONNECTING -> R.string.console_cancel
                else -> R.string.console_pc_listening
            }
        )
    val description =
        stringResource(
            when {
                !enabled -> R.string.console_pc_offline
                state == PcAudioChannelState.OFF -> R.string.console_start_pc_audio
                state == PcAudioChannelState.CONNECTING -> R.string.console_cancel
                else -> R.string.console_stop_pc_audio
            }
        )
    Box(
        modifier =
            modifier
                .heightIn(min = GeometryTokens.size.hitMin)
                .clickable(
                    enabled = enabled,
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = {
                        if (hapticsEnabled) view.performDetentHaptic()
                        if (state == PcAudioChannelState.OFF) onStart() else onStop()
                    },
                )
                .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.heightIn(min = GeometryTokens.size.pcStripPadHeight)
                    .focusRing(focused, GeometryTokens.radius.md, colors.state.focusRing)
                    .clip(shape)
                    .background(containerColor)
                    .border(borderWidth, borderColor, shape)
                    .padding(
                        horizontal = GeometryTokens.space.step3,
                        vertical = GeometryTokens.space.step2,
                    ),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                when {
                    !enabled || state == PcAudioChannelState.OFF ->
                        Icon(
                            imageVector = OmamicIcons.Headphones,
                            contentDescription = null,
                            modifier = Modifier.size(GeometryTokens.size.iconSm),
                            tint = contentColor,
                        )
                    state == PcAudioChannelState.LISTENING ->
                        Icon(
                            imageVector = OmamicIcons.SpeakerHigh,
                            contentDescription = null,
                            modifier = Modifier.size(GeometryTokens.size.iconSm),
                            tint = contentColor,
                        )
                    else -> Unit
                }
                Text(
                    text = label,
                    style = TypeTokens.action,
                    color = contentColor,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            if (enabled && pressed) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
        }
    }
}

@Composable
private fun PcAudioDeckPad(
    state: PcAudioChannelState,
    enabled: Boolean,
    hapticsEnabled: Boolean,
    onStart: () -> Unit,
    onStop: () -> Unit,
) {
    val colors = LocalThemeColors.current
    if (!enabled) {
        ChannelPad(
            onClick = {},
            containerColor = colors.component.disabledContainer,
            borderColor = colors.border.subtle,
            borderWidth = GeometryTokens.stroke.hairline,
            focusRingColor = colors.state.focusRing,
            hapticsEnabled = hapticsEnabled,
            enabled = false,
            padHeight = GeometryTokens.size.transportPadHeight,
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
                    tint = colors.component.disabledForeground,
                )
                Text(
                    text = stringResource(R.string.console_pc_listen),
                    style = TypeTokens.action,
                    color = colors.component.disabledForeground,
                    maxLines = 1,
                )
            }
        }
        return
    }
    when (state) {
        PcAudioChannelState.OFF -> {
            ChannelPad(
                onClick = onStart,
                containerColor = colors.bg.surfaceElevated,
                borderColor = colors.border.default,
                borderWidth = GeometryTokens.stroke.hairline,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                padHeight = GeometryTokens.size.transportPadHeight,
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
                        text = stringResource(R.string.console_pc_listen),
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
                padHeight = GeometryTokens.size.transportPadHeight,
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
                padHeight = GeometryTokens.size.transportPadHeight,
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
                        text = stringResource(R.string.console_pc_listening),
                        style = TypeTokens.action,
                        color = colors.accent.onSubtle,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MicConsoleDeck(
    ui: UiState,
    mic: MicChannelState,
    meter: MeterController,
    hapticsEnabled: Boolean,
    compact: Boolean,
    fillHeight: Boolean,
    stressed: Boolean,
    onOpenVoice: () -> Unit,
    onStart: () -> Unit,
    onToggleMute: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val audioEnabled = isConsoleAudioEnabled(ui)
    val linking = ui.pending || ui.state == SessionState.RECONNECTING
    val startedAtElapsedMs = if (audioEnabled) ui.sessionStartedAtElapsedMs else null
    val elapsedSeconds = rememberSessionTimer(startedAtElapsedMs)
    val showTimer = startedAtElapsedMs != null && mic != MicChannelState.OFF
    val clipVisible = audioEnabled && mic == MicChannelState.LIVE && meter.clipLatched
    val (deckContainerColor, deckBorderColor, deckBorderWidth) =
        when {
            !audioEnabled ->
                Triple(colors.bg.surface, colors.border.subtle, GeometryTokens.stroke.hairline)
            mic == MicChannelState.OFF ->
                Triple(colors.bg.surface, colors.border.subtle, GeometryTokens.stroke.hairline)
            mic == MicChannelState.LIVE ->
                Triple(colors.bg.surface, colors.border.default, GeometryTokens.stroke.hairline)
            mic == MicChannelState.MUTED ->
                Triple(
                    colors.status.dangerSubtle,
                    colors.status.danger,
                    GeometryTokens.stroke.active,
                )
            else -> Triple(colors.bg.surface, colors.border.strong, GeometryTokens.stroke.hairline)
        }
    val contentPadding =
        if (compact) {
            PaddingValues(
                horizontal = GeometryTokens.space.step3,
                vertical = GeometryTokens.space.step2,
            )
        } else {
            PaddingValues(GeometryTokens.space.step3)
        }
    val spacing = if (compact) GeometryTokens.space.step2 else GeometryTokens.space.step3
    SurfaceCard(
        modifier = modifier,
        cornerRadius = GeometryTokens.radius.lg,
        contentPadding = contentPadding,
        containerColor = deckContainerColor,
        borderColor = deckBorderColor,
        borderWidth = deckBorderWidth,
    ) {
        Column(
            modifier =
                Modifier.fillMaxWidth()
                    .then(if (fillHeight) Modifier.fillMaxSize() else Modifier)
                    .alpha(if (audioEnabled) 1f else GeometryTokens.offlineDeckAlpha),
            verticalArrangement = Arrangement.spacedBy(spacing),
        ) {
            Column(
                modifier =
                    Modifier.fillMaxWidth().then(if (fillHeight) Modifier.weight(1f) else Modifier),
                verticalArrangement = Arrangement.spacedBy(spacing),
            ) {
                MicBeaconRow(
                    mic = mic,
                    audioEnabled = audioEnabled,
                    linking = linking,
                    compact = compact,
                    stressed = stressed,
                    hapticsEnabled = hapticsEnabled,
                    onStop = onStop,
                )
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    PeakReadout(
                        provider = meter::readoutDbfs,
                        active = audioEnabled && mic == MicChannelState.LIVE,
                        compact = compact,
                        contentDescription = stringResource(R.string.console_peak_desc),
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ClipBadgeSlot(
                            visible = clipVisible,
                            onClick = {
                                if (hapticsEnabled) view.performDetentHaptic()
                                meter.clearClip()
                            },
                        )
                        if (showTimer) {
                            Text(
                                text = formatElapsedSeconds(elapsedSeconds),
                                style = TypeTokens.monoValue,
                                color = colors.fg.secondary,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
                val minScopeHeight =
                    if (compact) GeometryTokens.size.meterScopeCompactHeight
                    else GeometryTokens.size.meterScopeMinHeight
                LevelScope(
                    historySampleAt =
                        if (audioEnabled) meter::historySampleAt else { _ -> METER_MIN_DBFS },
                    historyVersion = meter::historyVersion,
                    muted = audioEnabled && mic == MicChannelState.MUTED,
                    showScaleLabels = true,
                    modifier =
                        if (fillHeight) {
                            Modifier.fillMaxWidth().weight(1f).heightIn(min = minScopeHeight)
                        } else {
                            Modifier.fillMaxWidth()
                                .height(
                                    if (compact) GeometryTokens.size.meterScopeCompactHeight
                                    else GeometryTokens.size.meterHistoryHeight
                                )
                        },
                )
                DspPatchBar(
                    modules = activeDspModules(ui),
                    enabled = audioEnabled,
                    onClick = onOpenVoice,
                )
            }
            MicDeckThumbPad(
                state = mic,
                audioEnabled = audioEnabled,
                linking = linking,
                compact = compact,
                hapticsEnabled = hapticsEnabled,
                onStart = onStart,
                onToggleMute = onToggleMute,
                onStop = onStop,
            )
        }
    }
}

@Composable
private fun MicBeaconRow(
    mic: MicChannelState,
    audioEnabled: Boolean,
    linking: Boolean,
    compact: Boolean,
    stressed: Boolean,
    hapticsEnabled: Boolean,
    onStop: () -> Unit,
) {
    val colors = LocalThemeColors.current
    val beaconColor =
        when {
            !audioEnabled -> if (linking) colors.status.warning else colors.fg.muted
            mic == MicChannelState.LIVE -> colors.accent.primary
            mic == MicChannelState.MUTED -> colors.status.danger
            mic == MicChannelState.OFF -> colors.fg.muted
            else -> colors.status.warning
        }
    val beaconLabel =
        if (!audioEnabled) {
            stringResource(
                if (linking) R.string.console_status_linking else R.string.console_status_offline
            )
        } else {
            micBeaconLabel(mic)
        }
    val beaconStyle = if (compact || stressed) TypeTokens.title else TypeTokens.display
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
        ) {
            Text(
                text = stringResource(R.string.console_mic_eyebrow),
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
                maxLines = 1,
            )
            Row(
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier =
                        Modifier.size(GeometryTokens.size.statusDotLg)
                            .clip(CircleShape)
                            .background(beaconColor)
                )
                Text(
                    text = beaconLabel,
                    style = beaconStyle,
                    color = beaconColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (audioEnabled && mic != MicChannelState.OFF) {
            DeckStopKey(hapticsEnabled = hapticsEnabled, onClick = onStop)
        }
    }
}

@Composable
private fun DeckStopKey(hapticsEnabled: Boolean, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val view = LocalView.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.md)
    val label = stringResource(R.string.console_stop)
    Box(
        modifier =
            Modifier.heightIn(min = GeometryTokens.size.hitMin)
                .widthIn(min = GeometryTokens.size.hitMin)
                .clickable(
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = {
                        if (hapticsEnabled) view.performConfirmHaptic()
                        onClick()
                    },
                ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier =
                Modifier.height(GeometryTokens.size.deckStopKeyHeight)
                    .focusRing(focused, GeometryTokens.radius.md, colors.state.focusRing)
                    .clip(shape)
                    .background(colors.bg.surfaceElevated)
                    .border(GeometryTokens.stroke.hairline, colors.border.default, shape)
                    .padding(horizontal = GeometryTokens.space.step3),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = OmamicIcons.X,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconSm),
                    tint = colors.fg.primary,
                )
                Text(
                    text = label,
                    style = TypeTokens.action,
                    color = colors.fg.primary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            if (pressed) {
                Box(Modifier.matchParentSize().background(colors.state.pressed))
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DspPatchBar(
    modules: List<DspPatchModule>,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val shape = RoundedCornerShape(GeometryTokens.radius.sm)
    val chipShape = RoundedCornerShape(GeometryTokens.radius.xs)
    val labels =
        if (modules.isEmpty()) {
            listOf(stringResource(R.string.console_dsp_direct))
        } else {
            modules.map { module -> dspModuleLabel(module) }
        }
    val description = stringResource(R.string.voice_title) + " · " + labels.joinToString(" · ")
    val containerColor =
        if (enabled) colors.bg.surfaceSubtle else colors.component.disabledContainer
    val chipColor = if (enabled) colors.bg.surfaceElevated else colors.component.disabledContainer
    val iconColor = if (enabled) colors.fg.muted else colors.component.disabledForeground
    Box(
        modifier =
            modifier
                .fillMaxWidth()
                .heightIn(min = GeometryTokens.size.hitMin)
                .focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                .clip(shape)
                .background(containerColor)
                .border(GeometryTokens.stroke.hairline, colors.border.subtle, shape)
                .clickable(
                    enabled = enabled,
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
                    .padding(
                        horizontal = GeometryTokens.space.step3,
                        vertical = GeometryTokens.space.step2,
                    ),
            horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FlowRow(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
                verticalArrangement = Arrangement.spacedBy(GeometryTokens.space.step1),
            ) {
                labels.forEach { tag ->
                    Box(
                        modifier =
                            Modifier.clip(chipShape)
                                .background(chipColor)
                                .border(
                                    GeometryTokens.stroke.hairline,
                                    colors.border.subtle,
                                    chipShape,
                                )
                                .padding(
                                    horizontal = GeometryTokens.space.step2,
                                    vertical = GeometryTokens.space.step1,
                                )
                    ) {
                        Text(
                            text = tag,
                            style = TypeTokens.monoMicro,
                            color =
                                when {
                                    !enabled -> colors.component.disabledForeground
                                    modules.isEmpty() -> colors.fg.muted
                                    else -> colors.fg.primary
                                },
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
            Icon(
                imageVector = OmamicIcons.SlidersHorizontal,
                contentDescription = null,
                modifier = Modifier.size(GeometryTokens.size.iconSm),
                tint = iconColor,
            )
        }
        if (enabled && pressed) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

@Composable
private fun dspModuleLabel(module: DspPatchModule): String =
    stringResource(
        when (module) {
            DspPatchModule.DENOISE -> R.string.console_dsp_denoise
            DspPatchModule.LOW_CUT -> R.string.console_dsp_low_cut
            DspPatchModule.EQ -> R.string.console_dsp_eq
            DspPatchModule.GATE -> R.string.console_dsp_gate
            DspPatchModule.AUTO_LEVEL -> R.string.console_dsp_auto_level
        }
    )

@Composable
private fun ChannelPad(
    onClick: () -> Unit,
    containerColor: Color,
    borderColor: Color,
    borderWidth: Dp,
    focusRingColor: Color,
    hapticsEnabled: Boolean,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    padHeight: Dp = GeometryTokens.size.channelPadHeight,
    useMuteHaptic: Boolean? = null,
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
                .heightIn(min = maxOf(padHeight, GeometryTokens.size.hitMin))
                .height(padHeight)
                .focusRing(focused, GeometryTokens.radius.md, focusRingColor)
                .clip(shape)
                .background(containerColor)
                .border(borderWidth, borderColor, shape)
                .clickable(
                    enabled = enabled,
                    interactionSource = source,
                    indication = null,
                    role = Role.Button,
                    onClick = {
                        if (hapticsEnabled) {
                            if (useMuteHaptic != null) {
                                view.performMuteHaptic(muted = useMuteHaptic)
                            } else {
                                view.performDetentHaptic()
                            }
                        }
                        onClick()
                    },
                ),
        contentAlignment = Alignment.Center,
    ) {
        content()
        if (enabled && pressed) {
            Box(Modifier.matchParentSize().background(colors.state.pressed))
        }
    }
}

@Composable
private fun MicDeckThumbPad(
    state: MicChannelState,
    audioEnabled: Boolean,
    linking: Boolean,
    compact: Boolean,
    hapticsEnabled: Boolean,
    onStart: () -> Unit,
    onToggleMute: () -> Unit,
    onStop: () -> Unit,
) {
    val colors = LocalThemeColors.current
    val padHeight =
        if (compact) GeometryTokens.size.transportPadHeight else GeometryTokens.size.controlHero
    if (!audioEnabled) {
        ChannelPad(
            onClick = {},
            containerColor = colors.component.disabledContainer,
            borderColor = colors.border.subtle,
            borderWidth = GeometryTokens.stroke.hairline,
            focusRingColor = colors.state.focusRing,
            hapticsEnabled = hapticsEnabled,
            enabled = false,
            padHeight = padHeight,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = OmamicIcons.MicrophoneSlash,
                    contentDescription = null,
                    modifier = Modifier.size(GeometryTokens.size.iconLg),
                    tint = colors.component.disabledForeground,
                )
                Text(
                    text =
                        stringResource(
                            if (linking) R.string.console_status_linking
                            else R.string.console_pc_offline
                        ),
                    style = TypeTokens.heading,
                    color = colors.component.disabledForeground,
                    maxLines = 1,
                )
            }
        }
        return
    }
    when (state) {
        MicChannelState.OFF -> {
            ChannelPad(
                onClick = onStart,
                containerColor = colors.bg.surfaceElevated,
                borderColor = colors.border.default,
                borderWidth = GeometryTokens.stroke.hairline,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                padHeight = padHeight,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.Microphone,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconLg),
                        tint = colors.fg.primary,
                    )
                    Text(
                        text = stringResource(R.string.console_start_mic),
                        style = TypeTokens.heading,
                        color = colors.fg.primary,
                        maxLines = 1,
                    )
                }
            }
        }
        MicChannelState.CONNECTING -> {
            ChannelPad(
                onClick = onStop,
                containerColor = colors.bg.surfaceElevated,
                borderColor = colors.border.strong,
                borderWidth = GeometryTokens.stroke.active,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                padHeight = padHeight,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier =
                        Modifier.fillMaxWidth().padding(horizontal = GeometryTokens.space.step4),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.console_connecting),
                        style = TypeTokens.heading,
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
        MicChannelState.LIVE -> {
            ChannelPad(
                onClick = onToggleMute,
                containerColor = colors.accent.primary,
                borderColor = Color.Transparent,
                borderWidth = GeometryTokens.stroke.hairline,
                focusRingColor = colors.accent.onPrimary,
                hapticsEnabled = hapticsEnabled,
                padHeight = padHeight,
                useMuteHaptic = true,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.MicrophoneSlash,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconLg),
                        tint = colors.accent.onPrimary,
                    )
                    Text(
                        text = stringResource(R.string.console_mute),
                        style = TypeTokens.title,
                        color = colors.accent.onPrimary,
                        maxLines = 1,
                    )
                }
            }
        }
        MicChannelState.MUTED -> {
            ChannelPad(
                onClick = onToggleMute,
                containerColor = colors.bg.surface,
                borderColor = colors.status.danger,
                borderWidth = GeometryTokens.stroke.active,
                focusRingColor = colors.state.focusRing,
                hapticsEnabled = hapticsEnabled,
                padHeight = padHeight,
                useMuteHaptic = false,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = OmamicIcons.Microphone,
                        contentDescription = null,
                        modifier = Modifier.size(GeometryTokens.size.iconLg),
                        tint = colors.status.danger,
                    )
                    Text(
                        text = stringResource(R.string.console_unmute),
                        style = TypeTokens.title,
                        color = colors.status.danger,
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
            OmamicBrandLockup(markSize = GeometryTokens.size.brandMarkHero)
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
    val status = consoleStatusPresentation(ui = ui)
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
            segments = status.segments,
            textColor = if (status.isWarning) colors.status.warning else colors.fg.muted,
            modifier =
                Modifier.heightIn(min = GeometryTokens.size.telemetryFooterHeight)
                    .padding(
                        horizontal = GeometryTokens.space.step4,
                        vertical = GeometryTokens.space.step1,
                    ),
        )
    }
}

private data class ConsoleStatusPresentation(val segments: List<String>, val isWarning: Boolean)

@Composable
private fun consoleStatusPresentation(ui: UiState): ConsoleStatusPresentation =
    when (val status = consoleStatusLine(ui)) {
        ConsoleStatusLine.Linking ->
            ConsoleStatusPresentation(
                segments = listOf(stringResource(R.string.console_telemetry_linking)),
                isWarning = false,
            )
        ConsoleStatusLine.Offline ->
            ConsoleStatusPresentation(
                segments = listOf(stringResource(R.string.console_telemetry_offline)),
                isWarning = false,
            )
        ConsoleStatusLine.Connected ->
            ConsoleStatusPresentation(
                segments = listOf(stringResource(R.string.console_telemetry_connected)),
                isWarning = false,
            )
        is ConsoleStatusLine.Streaming -> {
            val latencyText =
                status.rttMs?.let {
                    stringResource(
                        R.string.console_telemetry_rtt,
                        String.format(Locale.US, "%.1f", it),
                    )
                }
            if (status.drops > 0uL) {
                val segments = buildList {
                    if (latencyText != null) add(latencyText)
                    add(stringResource(R.string.console_telemetry_drops, status.drops.toString()))
                }
                ConsoleStatusPresentation(segments = segments, isWarning = true)
            } else {
                val segments = buildList {
                    add(latencyText ?: stringResource(R.string.console_telemetry_live))
                    if (status.usb) add(stringResource(R.string.route_link_usb))
                }
                ConsoleStatusPresentation(segments = segments, isWarning = false)
            }
        }
    }

@Composable
private fun pcAudioOutputLabel(ui: UiState): String {
    val routes = ui.snapshot?.desktopRoutes
    val effective = routes?.effectiveRoute
    val endpoint = routes?.endpoints?.firstOrNull { it.name == effective }
    return when {
        effective == null -> stringResource(R.string.route_output_default)
        endpoint == null -> effective
        endpoint.label.isBlank() -> endpoint.name
        else -> endpoint.label
    }
}

@Composable
private fun micBeaconLabel(state: MicChannelState): String =
    stringResource(
        when (state) {
            MicChannelState.OFF -> R.string.console_off
            MicChannelState.CONNECTING -> R.string.console_status_connecting
            MicChannelState.LIVE -> R.string.console_status_live
            MicChannelState.MUTED -> R.string.console_status_muted
        }
    )

@Composable
private fun PeakReadout(
    provider: () -> Float,
    active: Boolean,
    compact: Boolean,
    contentDescription: String,
    modifier: Modifier = Modifier,
) {
    val colors = LocalThemeColors.current
    val fontScale = LocalDensity.current.fontScale
    val valueStyle =
        if (compact || fontScale > 1.15f) TypeTokens.monoMetric else TypeTokens.monoHero
    val placeholder = stringResource(R.string.console_peak_inactive)
    val unit = stringResource(R.string.console_db)
    Row(
        modifier =
            modifier.semantics(mergeDescendants = true) {
                this.contentDescription = contentDescription
            },
        horizontalArrangement = Arrangement.spacedBy(GeometryTokens.space.step2),
        verticalAlignment = Alignment.Bottom,
    ) {
        PeakValueBasicText(
            provider = provider,
            active = active,
            placeholder = placeholder,
            style = valueStyle,
            color = if (active) colors.fg.primary else colors.fg.muted,
            modifier = Modifier.alignByBaseline(),
        )
        if (active) {
            Text(
                text = unit,
                style = TypeTokens.monoMicro,
                color = colors.fg.muted,
                maxLines = 1,
                softWrap = false,
                modifier = Modifier.alignByBaseline(),
            )
        }
    }
}

@Composable
private fun PeakValueBasicText(
    provider: () -> Float,
    active: Boolean,
    placeholder: String,
    style: TextStyle,
    color: Color,
    modifier: Modifier = Modifier,
) {
    val text = if (active) formatDbfs(provider()) else placeholder
    BasicText(
        text = text,
        style = style.copy(color = color),
        maxLines = 1,
        softWrap = false,
        overflow = TextOverflow.Clip,
        modifier = modifier,
    )
}

@Composable
private fun ClipBadgeSlot(visible: Boolean, onClick: () -> Unit) {
    val colors = LocalThemeColors.current
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val description = stringResource(R.string.clip_desc)
    val slotModifier =
        Modifier.widthIn(min = GeometryTokens.size.clipSlotWidth)
            .heightIn(min = GeometryTokens.size.hitMin)
            .then(
                if (visible) {
                    Modifier.focusRing(focused, GeometryTokens.radius.sm, colors.state.focusRing)
                        .clickable(
                            interactionSource = source,
                            indication = null,
                            role = Role.Button,
                            onClick = onClick,
                        )
                        .semantics { contentDescription = description }
                } else {
                    Modifier
                }
            )
    Box(modifier = slotModifier, contentAlignment = Alignment.Center) {
        if (visible) {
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
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

@Composable
private fun rememberSessionTimer(startedAtElapsedMs: Long?): Long {
    var elapsedSeconds by
        remember(startedAtElapsedMs) {
            mutableLongStateOf(
                if (startedAtElapsedMs == null) 0L
                else {
                    ((SystemClock.elapsedRealtime() - startedAtElapsedMs) /
                            MotionTokens.clockTickMillis)
                        .coerceAtLeast(0L)
                }
            )
        }
    LaunchedEffect(startedAtElapsedMs) {
        if (startedAtElapsedMs == null) {
            elapsedSeconds = 0L
            return@LaunchedEffect
        }
        while (true) {
            elapsedSeconds =
                ((SystemClock.elapsedRealtime() - startedAtElapsedMs) /
                        MotionTokens.clockTickMillis)
                    .coerceAtLeast(0L)
            delay(MotionTokens.clockTickMillis)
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
    offlineBarVisible: Boolean,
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
    if (ui.state == SessionState.RECONNECTING && !offlineBarVisible) {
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
    if (
        failure != null &&
            failure !is Failure.NoDesktopSelected &&
            !(offlineBarVisible && isOfflineLinkFailure(failure))
    ) {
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

private fun formatDbfs(value: Float): String {
    val sanitized = if (value > -0.05f && value < 0.05f) 0f else value
    return String.format(Locale.US, "%.1f", sanitized)
}
