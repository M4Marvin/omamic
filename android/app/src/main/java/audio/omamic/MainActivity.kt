package audio.omamic

import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Ads.start(this)
        // Edge to edge: the base colour reaches under both system bars.
        enableEdgeToEdge()
        val vm = ViewModelProvider(this)[SessionViewModel::class.java]
        intent?.dataString?.let { vm.handlePairingUri(it) }
        setContent {
            // The core's permission asks arrive here, through the gate.
            var pending by remember { mutableStateOf<List<String>>(emptyList()) }
            val permissions =
                rememberLauncherForActivityResult(
                    ActivityResultContracts.RequestMultiplePermissions()
                ) {
                    val granted =
                        pending.all { permission ->
                            checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
                        }
                    pending = emptyList()
                    PermissionGate.answered(granted)
                }
            LaunchedEffect(Unit) {
                PermissionGate.launcher = { needed ->
                    pending = needed
                    permissions.launch(needed.toTypedArray())
                }
            }
            // Whether onboarding still owes the local-network ask; it flips as soon
            // as the permission exists, so the answer itself moves the screens on.
            var onboarding by remember { mutableStateOf(PermissionGate.needsLocalNetwork(this)) }
            OmamicTheme {
                val view by vm.view.collectAsStateWithLifecycle()
                val owner = LocalLifecycleOwner.current
                DisposableEffect(owner) {
                    val observer = LifecycleEventObserver { _, event ->
                        if (event == Lifecycle.Event.ON_START) vm.visible(true)
                        if (event == Lifecycle.Event.ON_STOP) vm.visible(false)
                        if (event == Lifecycle.Event.ON_RESUME)
                            onboarding = PermissionGate.needsLocalNetwork(this@MainActivity)
                    }
                    owner.lifecycle.addObserver(observer)
                    vm.visible(owner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
                    onDispose {
                        owner.lifecycle.removeObserver(observer)
                        vm.visible(false)
                    }
                }
                DevicesApp(
                    view = view,
                    start = vm::authorize,
                    stop = { vm.stop() },
                    connect = vm::connect,
                    pair = vm::pair,
                    scan = { raw, fromCamera -> vm.handlePairingUri(raw, fromCamera) },
                    confirmPair = vm::confirmPair,
                    cancelPair = vm::cancelPair,
                    select = vm::select,
                    refresh = vm::refreshDiscovery,
                    edit = vm::edit,
                    apply = vm::applyGains,
                    forget = vm::forget,
                    route = { revision, route -> vm.route(revision, route) },
                    refreshRoutes = vm::refreshRoutes,
                    voiceEdit = { edit -> vm.voiceEdit(edit) },
                    refreshReadings = vm::refreshReadings,
                    microphoneLevel = vm::microphoneLevel,
                    trusted = view.trusted,
                    setTrusted = vm::setTrusted,
                    onboarding = onboarding,
                    allowLocalNetwork = {
                        PermissionGate.requestLocalNetwork(this@MainActivity)
                        onboarding = PermissionGate.needsLocalNetwork(this@MainActivity)
                    },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val vm = ViewModelProvider(this)[SessionViewModel::class.java]
        intent.dataString?.let { vm.handlePairingUri(it) }
    }
}
