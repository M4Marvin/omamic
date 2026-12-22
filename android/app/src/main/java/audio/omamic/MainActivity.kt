package audio.omamic

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.ColorDrawable
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.Text
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import audio.omamic.design.components.OmamicDialog
import audio.omamic.design.components.PrimaryButton
import audio.omamic.design.components.SecondaryButton
import audio.omamic.design.theme.AppTheme
import audio.omamic.design.theme.AppThemeController
import audio.omamic.design.theme.LocalThemeColors
import audio.omamic.design.tokens.ColorTokens
import audio.omamic.design.tokens.ThemeMode
import audio.omamic.design.tokens.TypeTokens
import audio.omamic.ui.console.ConsoleScreen
import audio.omamic.ui.console.isMicActive
import audio.omamic.ui.console.isPcAudioActive

class MainActivity : ComponentActivity() {
    private val uiPreferences by lazy { UiPreferences(applicationContext) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val initialThemeId = uiPreferences.themeId()
        window.setBackgroundDrawable(
            ColorDrawable(ColorTokens.theme(initialThemeId).bg.canvas.toArgb())
        )
        if (savedInstanceState == null) consumePairingIntent(intent)
        val controller = application.sessionController()
        setContent {
            val themeController = remember { AppThemeController(initialThemeId) }
            var keepScreenAwake by rememberSaveable {
                mutableStateOf(uiPreferences.keepScreenAwake())
            }
            var hapticsEnabled by rememberSaveable {
                mutableStateOf(uiPreferences.hapticsEnabled())
            }
            val ui by controller.view.collectAsState()
            var micGranted by remember { mutableStateOf(hasMicPermission()) }
            var micDenied by rememberSaveable { mutableStateOf(false) }
            var micPermanentlyDenied by remember { mutableStateOf(false) }
            fun refreshPermissions() {
                val granted = hasMicPermission()
                micGranted = granted
                if (granted) {
                    micDenied = false
                    micPermanentlyDenied = false
                } else if (micDenied) {
                    micPermanentlyDenied =
                        !shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)
                }
            }
            val permissions =
                rememberLauncherForActivityResult(
                    ActivityResultContracts.RequestMultiplePermissions()
                ) { results ->
                    PermissionGate.answered(results)
                    if (results.containsKey(Manifest.permission.RECORD_AUDIO)) {
                        micDenied = results[Manifest.permission.RECORD_AUDIO] != true
                    }
                    refreshPermissions()
                }
            DisposableEffect(permissions) {
                val clear =
                    PermissionGate.installLauncher { needed ->
                        permissions.launch(needed.toTypedArray())
                    }
                onDispose { clear() }
            }
            var localNetworkDecision by remember { mutableStateOf<((Boolean) -> Unit)?>(null) }
            fun showPermissionRationale(onAllow: () -> Unit, onDeny: () -> Unit) {
                localNetworkDecision = { allow -> if (allow) onAllow() else onDeny() }
            }
            DisposableEffect(controller) {
                controller.localNetworkRationale = { onAllow, onDeny ->
                    showPermissionRationale(onAllow, onDeny)
                }
                onDispose { controller.localNetworkRationale = null }
            }
            DisposableEffect(controller) {
                val observer = LifecycleEventObserver { _, event ->
                    when (event) {
                        Lifecycle.Event.ON_START -> controller.visible(true)
                        Lifecycle.Event.ON_STOP -> controller.visible(false)
                        Lifecycle.Event.ON_RESUME -> refreshPermissions()
                        else -> Unit
                    }
                }
                lifecycle.addObserver(observer)
                controller.visible(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
                onDispose {
                    lifecycle.removeObserver(observer)
                    controller.visible(false)
                }
            }
            AppTheme(themeController) {
                val colors = LocalThemeColors.current
                val view = LocalView.current
                SideEffect {
                    if (!view.isInEditMode) {
                        val lightBars = colors.mode == ThemeMode.LIGHT
                        WindowCompat.getInsetsController(window, view).apply {
                            isAppearanceLightStatusBars = lightBars
                            isAppearanceLightNavigationBars = lightBars
                        }
                        window.setBackgroundDrawable(ColorDrawable(colors.bg.canvas.toArgb()))
                    }
                }
                val keepOn = keepScreenAwake && (isMicActive(ui) || isPcAudioActive(ui))
                SideEffect {
                    if (keepOn) {
                        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    } else {
                        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    }
                }
                DisposableEffect(Unit) {
                    onDispose { window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
                }
                ConsoleScreen(
                    ui = ui,
                    controller = controller,
                    hapticsEnabled = hapticsEnabled,
                    keepScreenAwake = keepScreenAwake,
                    micPermissionGranted = micGranted,
                    micPermanentlyDenied = micPermanentlyDenied,
                    onThemeSelected = { id ->
                        if (ColorTokens.themeOrNull(id) != null) {
                            themeController.switchTo(id)
                            uiPreferences.setThemeId(id)
                        }
                    },
                    onHapticsChange = { value ->
                        hapticsEnabled = value
                        uiPreferences.setHapticsEnabled(value)
                    },
                    onKeepScreenAwakeChange = { value ->
                        keepScreenAwake = value
                        uiPreferences.setKeepScreenAwake(value)
                    },
                    onRequestMicPermission = {
                        controller.authorize(
                            controller.view.value.settings.copy(
                                mic = true,
                                muted = false,
                                takeover = null,
                            )
                        )
                    },
                    onOpenAppSettings = { openAppSettings() },
                    onOpenHarness =
                        if (BuildConfig.DEBUG) {
                            { openHarness() }
                        } else {
                            null
                        },
                )
                val decision = localNetworkDecision
                if (decision != null) {
                    OmamicDialog(
                        visible = true,
                        title = stringResource(R.string.local_network_rationale_title),
                        onDismissRequest = {
                            localNetworkDecision = null
                            decision(false)
                        },
                        content = {
                            Text(
                                text = stringResource(R.string.local_network_rationale_body),
                                style = TypeTokens.bodySmall,
                                color = colors.fg.secondary,
                            )
                        },
                        actions = {
                            SecondaryButton(
                                text = stringResource(R.string.action_not_now),
                                fillWidth = false,
                                onClick = {
                                    localNetworkDecision = null
                                    decision(false)
                                },
                            )
                            PrimaryButton(
                                text = stringResource(R.string.action_allow),
                                fillWidth = false,
                                onClick = {
                                    localNetworkDecision = null
                                    decision(true)
                                },
                            )
                        },
                    )
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        consumePairingIntent(intent)
    }

    private fun consumePairingIntent(intent: Intent?) {
        val uri = intent?.dataString ?: return
        intent.data = null
        application.sessionController().handlePairingUri(uri)
    }

    private fun hasMicPermission(): Boolean =
        checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun openAppSettings() {
        startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName"))
        )
    }

    private fun openHarness() {
        startActivity(
            Intent()
                .setClassName(
                    packageName,
                    "audio.omamic.design.preview.DesignSystemHarnessActivity",
                )
        )
    }
}
