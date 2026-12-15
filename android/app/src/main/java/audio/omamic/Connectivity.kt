package audio.omamic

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

private fun isLocalCaps(caps: NetworkCapabilities?): Boolean =
    caps != null &&
        (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
            (Build.VERSION.SDK_INT >= 33 && caps.hasTransport(NetworkCapabilities.TRANSPORT_USB)))

/**
 * Whether a local network is reachable right now: Wi-Fi, ethernet, or (from Android 13) a USB
 * tether. The screens use it to say "No Wi-Fi" instead of pretending to connect.
 */
@Composable
internal fun rememberLocalNetworkAvailable(): State<Boolean> {
    val context = LocalContext.current
    val available = remember { mutableStateOf(true) }
    DisposableEffect(context) {
        val manager = context.getSystemService(ConnectivityManager::class.java)
        val localNetworks = LinkedHashSet<Network>()
        fun publish() {
            available.value = synchronized(localNetworks) { localNetworks.isNotEmpty() }
        }
        fun seed() {
            val connectivity = manager ?: return
            @Suppress("DEPRECATION") val all = connectivity.allNetworks
            synchronized(localNetworks) {
                all.forEach { network ->
                    if (isLocalCaps(connectivity.getNetworkCapabilities(network)))
                        localNetworks.add(network)
                }
                connectivity.activeNetwork?.let { network ->
                    if (isLocalCaps(connectivity.getNetworkCapabilities(network)))
                        localNetworks.add(network)
                }
            }
        }
        val request =
            NetworkRequest.Builder()
                .apply {
                    addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
                    if (Build.VERSION.SDK_INT >= 33)
                        addTransportType(NetworkCapabilities.TRANSPORT_USB)
                }
                .build()
        val callback =
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    val caps = manager?.getNetworkCapabilities(network)
                    synchronized(localNetworks) {
                        if (isLocalCaps(caps)) localNetworks.add(network)
                    }
                    publish()
                }

                override fun onCapabilitiesChanged(
                    network: Network,
                    networkCapabilities: NetworkCapabilities,
                ) {
                    synchronized(localNetworks) {
                        if (isLocalCaps(networkCapabilities)) localNetworks.add(network)
                        else localNetworks.remove(network)
                    }
                    publish()
                }

                override fun onLost(network: Network) {
                    synchronized(localNetworks) { localNetworks.remove(network) }
                    publish()
                }
            }
        seed()
        publish()
        manager?.registerNetworkCallback(request, callback)
        onDispose { manager?.unregisterNetworkCallback(callback) }
    }
    return available
}
