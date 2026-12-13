package audio.omamic

import android.content.ClipData
import android.content.ClipboardManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import audio.omamic.native.Computer
import audio.omamic.native.Failure
import audio.omamic.native.Link
import audio.omamic.native.Route
import audio.omamic.native.SavedComputer
import audio.omamic.native.Settings
import audio.omamic.native.VoiceEdit
import kotlinx.coroutines.launch

private enum class Screen {
    Home,
    Computers,
    Settings,
}

@Composable
internal fun DevicesApp(
    view: UiState?,
    start: (Settings?) -> Unit,
    stop: () -> Unit,
    connect: () -> Unit,
    pair: (Computer) -> Unit,
    scan: (String, Boolean) -> Unit,
    confirmPair: () -> Unit,
    cancelPair: () -> Unit,
    select: (SavedComputer) -> Unit,
    refresh: () -> Unit,
    edit: (Settings) -> Unit,
    apply: () -> Unit,
    forget: () -> Unit,
    route: (ULong, Route) -> Unit = { _, _ -> },
    refreshRoutes: () -> Unit = {},
    refreshReadings: () -> Unit = {},
    microphoneLevel: () -> Float? = { null },
    voiceEdit: (VoiceEdit) -> Unit = {},
    trusted: Boolean = true,
    setTrusted: (Boolean) -> Unit = {},
    onboarding: Boolean = false,
    allowLocalNetwork: () -> Unit = {},
) {
    val ui = view ?: UiState.empty()
    val context = LocalContext.current
    var screen by rememberSaveable { mutableStateOf(Screen.Home) }
    BackHandler(enabled = screen != Screen.Home) { screen = Screen.Home }
    var lastSelected by remember { mutableStateOf(ui.selected) }
    LaunchedEffect(ui.selected) {
        if (ui.selected != lastSelected) {
            lastSelected = ui.selected
            if (ui.selected != null) screen = Screen.Home
        }
    }
    val status = remember(view) { Snapshot(view ?: UiStateInit()) }
    val busy = ui.session.audioPending || ui.pairingName != null
    val selected = ui.saved.firstOrNull { it.fingerprint == ui.selected }
    val wifi = rememberLocalNetworkAvailable().value
    val onUsb = ui.selectedOnUsb || ui.link == Link.USB
    val noWifi = !wifi && !onUsb    // Before the local-network permission, nothing else exists yet: the onboarding
    // screen is the app, and the system dialog only comes when it is asked for.
    if (onboarding) {
        Onboarding(
            denied = ui.messageKind == NoteKind.LOCAL_NETWORK_NEEDED,
            allowLocalNetwork = allowLocalNetwork,
        )
        return
    }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    val showToast: (String) -> Unit = { text ->
        scope.launch { snackbar.showSnackbar(text, duration = SnackbarDuration.Short) }
    }
    // The session failure, once per view: banners render inline, toasts snackbar,
    // dialogs wait for a decision. Quiet hides everything but while connected.
    // A refusal the computer explained per direction is more specific than
    // its generic verdict; prefer it for the banner. The listening direction
    // speaks for itself in its card.
    val failure =
        (ui.session.directionErrors[0]?.takeIf { it.kind != FailureKind.HIDDEN }
            ?: ui.session.error)
            ?.takeUnless { ui.quiet && !status.connected }
    var dialogFailure by remember { mutableStateOf<Failure?>(null) }
    val sessionFailure = view?.error
    val toastText = failure?.takeIf { it.kind == FailureKind.TOAST }?.text?.resolve()
    LaunchedEffect(toastText) { toastText?.let(showToast) }
    LaunchedEffect(sessionFailure) {
        if (sessionFailure != null && failure?.kind == FailureKind.DIALOG)
            dialogFailure = sessionFailure
    }
    // The pairing confirmation is a moment, not furniture: it arrives as a
    // short snackbar and leaves on its own.
    val pairingNote = ui.message?.takeIf { ui.messageKind == NoteKind.PAIRED_WITH }
    val pairingText = pairingNote?.resolve()
    LaunchedEffect(pairingText) {
        pairingText?.let { snackbar.showSnackbar(it, duration = SnackbarDuration.Short) }
    }
    fun copyReport() {
        context
            .getSystemService(ClipboardManager::class.java)
            .setPrimaryClip(
                ClipData.newPlainText(
                    context.getString(R.string.diagnostics),
                    diagnosticText(diagnostics(context.inEnglish(), ui, status)),
                )
            )
    }
    fun act(action: FailureAction, failure: Failure) {
        when (action) {
            FailureAction.RETRY, FailureAction.RETRY_NOW, FailureAction.TRY_AGAIN -> connect()
            FailureAction.UNPAIR -> forget()
            FailureAction.REPAIR -> {
                forget()
                screen = Screen.Computers
            }
            FailureAction.TAKE_OVER ->
                start(
                    ui.settings.copy(
                        // Take over whichever direction this phone was driving.
                        mic = !ui.settings.playback,
                        playback = ui.settings.playback,
                        muted = false,
                        input = 0,
                        output = 0,
                        takeover = status.generation,
                    )
                )
            FailureAction.DISMISS -> dialogFailure = null
            FailureAction.SWITCH -> refreshRoutes()
            FailureAction.COPY_LOGS -> copyReport()
            FailureAction.NONE -> {}
        }
    }
    val scrolls = Screen.entries.associateWith { rememberScrollState() }
    // The paired home is four locked vertical zones; it never scrolls, so expanding
    // Listen can never displace the mic controls.
    val locked =
        screen == Screen.Home && selected != null && ui.pairingName == null
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            Box(Modifier.fillMaxWidth().statusBarsPadding(), contentAlignment = Alignment.Center) {
                Row(
                    Modifier.height(56.dp)
                        .widthIn(max = 600.dp)
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (screen != Screen.Home)
                        IconButton(onClick = { screen = Screen.Home }) {
                            Icon(
                                painterResource(R.drawable.ic_chevron_right),
                                contentDescription = stringResource(R.string.action_back),
                                modifier = Modifier.rotate(180f),
                            )
                        }
                    Text(
                        stringResource(
                            when (screen) {
                                Screen.Home -> R.string.app_short_name
                                Screen.Computers -> R.string.screen_computers
                                Screen.Settings -> R.string.screen_settings
                            }
                        ),
                        modifier = Modifier.weight(1f),
                        style = MaterialTheme.typography.titleLarge,
                    )
                    if (screen == Screen.Home)
                        IconButton(onClick = { screen = Screen.Settings }) {
                            Icon(
                                painterResource(R.drawable.ic_sliders),
                                contentDescription = stringResource(R.string.screen_settings),
                            )
                        }
                }
            }
        },
        bottomBar = { AdBanner() },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = 600.dp)
                    .fillMaxWidth()
                    .fillMaxHeight()
                    .then(
                        if (locked) Modifier
                        else Modifier.verticalScroll(scrolls.getValue(screen))
                    )
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                ui.message
                    ?.takeUnless { ui.messageKind == NoteKind.PAIRED_WITH }
                    ?.takeUnless { it == ui.session.error?.text }
                    ?.let { Notice(it.resolve()) }
                failure?.takeIf { it.kind == FailureKind.BANNER }?.let { surface ->
                    val bannerAction: (() -> Unit)? =
                        if (surface.action != FailureAction.NONE)
                            ({ sessionFailure?.let { f -> act(surface.action, f) } })
                        else null
                    Notice(
                        surface.text.resolve(),
                        error = true,
                        actionText = actionLabel(surface.action),
                        onAction = bannerAction,
                    )
                }
                when (screen) {
                    Screen.Home ->
                        when {
                            selected == null && ui.saved.isNotEmpty() -> {
                                Computers(
                                    ui,
                                    null,
                                    busy,
                                    select,
                                    pair,
                                    scan,
                                    confirmPair,
                                    cancelPair,
                                    refresh,
                                )
                            }
                            selected == null -> {
                                OmamicBars(Modifier.size(width = 54.dp, height = 40.dp))
                                Text(
                                    stringResource(R.string.home_add_title),
                                    style = MaterialTheme.typography.titleLarge,
                                )
                                Text(
                                    stringResource(R.string.home_add_body),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                AddComputer(ui, busy, pair, scan, confirmPair, cancelPair, refresh)
                            }
                            ui.pairingName != null -> {
                                PairingCard(ui, confirmPair, cancelPair)
                            }
                            else -> {
                                DeviceCard(
                                    selected,
                                    ui,
                                    status,
                                    busy,
                                    noWifi,
                                    select = select,
                                    connect = connect,
                                    change = { screen = Screen.Computers },
                                    forget = forget,
                                    pairAgain = pair,
                                    wifiSettings = { openWifiSettings(context) },
                                )
                                // The hero sits evenly between the device card and
                                // Listen: no dead void at the bottom, no drift.
                                Box(
                                    Modifier.weight(1f),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    MicHero(
                                        ui.settings,
                                        status,
                                        busy,
                                        host = selected.name,
                                        available = status.connected && !noWifi,
                                        noWifi = noWifi && !status.connected,
                                        start,
                                        microphoneLevel,
                                    )
                                }
                                ListenCard(
                                    ui.settings,
                                    status,
                                    busy,
                                    available = status.connected && !noWifi,
                                    start,
                                    edit,
                                    apply,
                                    route,
                                    refreshRoutes,
                                    showToast,
                                )
                            }
                        }
                    Screen.Computers ->
                        Computers(
                            ui,
                            selected,
                            busy,
                            select,
                            pair,
                            scan,
                            confirmPair,
                            cancelPair,
                            refresh,
                        )
                    Screen.Settings ->
                        SettingsScreen(
                            ui,
                            status,
                            busy,
                            edit,
                            apply,
                            voiceEdit,
                            refreshReadings,
                            microphoneLevel,
                            trusted,
                            setTrusted,
                        )
                }
            }
        }
    }
    dialogFailure?.let { failure ->
        val surface = failureSurface(failure, host = ui.desktop)
        AlertDialog(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
            onDismissRequest = { dialogFailure = null },
            text = { Text(surface.text.resolve()) },
            confirmButton = {
                if (surface.action != FailureAction.NONE)
                    TextButton(
                        onClick = {
                            dialogFailure = null
                            act(surface.action, failure)
                        }
                    ) {
                        Text(actionLabel(surface.action) ?: stringResource(R.string.action_ok))
                    }
            },
            dismissButton = {
                if (surface.action != FailureAction.DISMISS)
                    TextButton(onClick = { dialogFailure = null }) {
                        Text(stringResource(R.string.action_cancel))
                    }
            },
        )
    }
}

/** Wi-Fi settings, for the No Wi-Fi card's way out. */
internal fun openWifiSettings(context: android.content.Context) {
    context.startActivity(
        android.content.Intent(android.provider.Settings.ACTION_WIFI_SETTINGS)
            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
    )
}

/** The word on a failure's action button, or null when it has none. */@Composable
private fun actionLabel(action: FailureAction): String? =
    when (action) {
        FailureAction.RETRY -> stringResource(R.string.action_retry)
        FailureAction.RETRY_NOW -> stringResource(R.string.action_retry_now)
        FailureAction.UNPAIR -> stringResource(R.string.action_unpair)
        FailureAction.REPAIR -> stringResource(R.string.action_repair)
        FailureAction.TAKE_OVER -> stringResource(R.string.action_take_over)
        FailureAction.DISMISS -> stringResource(R.string.action_dismiss)
        FailureAction.SWITCH -> stringResource(R.string.action_switch)
        FailureAction.COPY_LOGS -> stringResource(R.string.action_copy_logs)
        FailureAction.TRY_AGAIN -> stringResource(R.string.action_try_again)
        FailureAction.NONE -> null
    }
