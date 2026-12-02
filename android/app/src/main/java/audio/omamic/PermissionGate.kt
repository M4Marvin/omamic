package audio.omamic

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build

/**
 * The one place effects meet the activity's permission launcher: the core asks, the activity runs
 * the system dialog, the answer goes back as an event.
 */
object PermissionGate {
    /** Installed by the activity; launches the system dialog. */
    @Volatile var launcher: ((permissions: List<String>) -> Unit)? = null

    /** Installed by the view model. */
    @Volatile var onPermissionOutcome: ((granted: Boolean, localNetwork: Boolean) -> Unit)? = null
    @Volatile var onStartDiscovery: (() -> Unit)? = null

    /** The outcome callback of the ask in flight. */
    @Volatile private var waiting: ((granted: Boolean, localNetwork: Boolean) -> Unit)? = null

    /** Android 17 asks the person before an app may reach the local network. */
    internal fun needsLocalNetwork(context: Context): Boolean =
        Build.VERSION.SDK_INT >= 37 &&
            context.checkSelfPermission(LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

    /** Asks for what the effect wanted. With nothing to ask, the outcome is granted at once. */
    fun ask(microphone: Boolean, notifications: Boolean, localNetwork: Boolean, context: Context) {
        val needed = buildList {
            if (
                microphone &&
                    context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) !=
                        PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.RECORD_AUDIO)
            }
            if (
                notifications &&
                    Build.VERSION.SDK_INT >= 33 &&
                    context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                        PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
            if (localNetwork && needsLocalNetwork(context)) {
                add(LOCAL_NETWORK)
            }
        }
        if (needed.isEmpty()) {
            answer(granted = true, localNetwork = false)
            return
        }
        waiting = { granted, wasLocal -> answer(granted, wasLocal) }
        val launcher = launcher
        if (launcher == null) {
            waiting = null
            answer(granted = false, localNetwork = localNetwork)
        } else {
            launcher(needed)
        }
    }

    /**
     * The shell wants discovery but the person hasn't been asked yet: park the ask
     * behind the onboarding screen. The dialog appears only when they tap the
     * allow button, so it can never race a banner on cold open.
     */
    @Volatile internal var deferredLocalNetwork: Boolean = false

    fun deferLocalNetwork() {
        deferredLocalNetwork = true
    }

    /**
     * The onboarding button: runs the system dialog now. A yes starts discovery; a no
     * tells the core, which says why not on the onboarding screen.
     */
    fun requestLocalNetwork(context: Context) {
        if (!needsLocalNetwork(context)) {
            deferredLocalNetwork = false
            onStartDiscovery?.invoke()
            return
        }
        waiting = { granted, _ ->
            deferredLocalNetwork = false
            if (granted) {
                onStartDiscovery?.invoke()
            } else {
                onPermissionOutcome?.invoke(false, true)
            }
        }
        val launcher = launcher
        if (launcher == null) {
            waiting = null
            onPermissionOutcome?.invoke(false, true)
        } else {
            launcher(listOf(LOCAL_NETWORK))
        }
    }

    /** The activity's launcher answer: were all the asked-for ones granted? */
    fun answered(granted: Boolean) {
        waiting?.invoke(granted, false)
        waiting = null
    }

    private fun answer(granted: Boolean, localNetwork: Boolean) {
        onPermissionOutcome?.invoke(granted, localNetwork)
    }

    private const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
}
