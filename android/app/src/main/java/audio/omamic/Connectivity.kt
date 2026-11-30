package audio.omamic

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext

/**
 * Whether a local network is reachable right now: Wi-Fi, ethernet, or (from Android 13)
 * a USB tether. The screens use it to say "No Wi-Fi" instead of pretending to connect.
 */
@Composable
internal fun rememberLocalNetworkAvailable(): State<Boolean> {
    val context = LocalContext.current
    val available = remember { mutableStateOf(true) }
    DisposableEffect(context) {
        val manager = context.getSystemService(ConnectivityManager::class.java)
        fun hasLocal(): Boolean =
            manager?.allNetworks.orEmpty().any { network ->
                val caps = manager.getNetworkCapabilities(network) ?: return@any false
                caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
                    (Build.VERSION.SDK_INT >= 33 &&
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_USB))
            }
        val request =
            NetworkRequest.Builder().apply {
                addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                if (Build.VERSION.SDK_INT >= 33)
                    addTransportType(NetworkCapabilities.TRANSPORT_USB)
            }.build()
        val callback =
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    available.value = true
                }

                override fun onLost(network: Network) {
                    // Another network may still hold the line; re-check.
                    available.value = hasLocal()
                }
            }
        available.value = hasLocal()
        manager?.registerNetworkCallback(request, callback)
        onDispose { manager?.unregisterNetworkCallback(callback) }
    }
    return available
}
