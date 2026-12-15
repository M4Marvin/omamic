package audio.omamic

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.Immutable
import audio.omamic.native.protocolVersion
import java.net.Inet6Address
import java.net.InetAddress
import java.util.concurrent.Executor

/** The computer advertises its protocol version over mDNS. */
internal val PROTOCOL_VERSION: String = protocolVersion().toString()

/** How long the mDNS burst may settle before the staged updates parse. */
private const val FLUSH_MS = 100L

private val VERSION = Regex("[0-9]{1,3}")

/** A computer's certificate fingerprint as it advertises it: SHA-256 in lowercase hex. */
internal val FINGERPRINT = Regex("[0-9a-f]{64}")

@Immutable
internal data class NearbyComputer(
    val name: String,
    val fingerprint: String,
    val endpoint: String,
    val endpoints: List<String> = listOf(endpoint),
    val version: String = PROTOCOL_VERSION,
) {
    val compatible
        get() = version == PROTOCOL_VERSION

    /** The computer speaks a later protocol than this app. */
    val newer
        get() = version.toInt() > PROTOCOL_VERSION.toInt()
}

/**
 * DNS-SD supplies addresses, never trust. Resolve serially on older Android versions, where
 * concurrent resolveService calls fail with ALREADY_ACTIVE.
 */
internal class NearbyDiscovery(
    private val context: Context,
    /** The worker everything here is confined to; never the main thread. */
    worker: Handler,
    private val failed: (UiText) -> Unit = {},
    private val changed: (List<NearbyComputer>) -> Unit,
) {
    private val nsd = context.getSystemService(NsdManager::class.java)

    /**
     * Android drops mDNS multicast while the Wi-Fi firmware is in power save, which makes computers
     * invisible to a scanning phone. Held only while discovery runs.
     */
    private val multicastLock by lazy {
        (context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager)
            ?.createMulticastLock("omamic-nsd")
            ?.apply { setReferenceCounted(false) }
    }
    private val worker = worker
    private val entries = linkedMapOf<String, NearbyComputer>()
    private val found = linkedMapOf<String, NsdServiceInfo>()
    private val queue = ArrayDeque<NsdServiceInfo>()
    private var listener: NsdManager.DiscoveryListener? = null
    private var wanted = false
    private var multicastHeld = false
    @Volatile
    internal var isRunning: Boolean = false
        private set

    private var epoch = 0
    private var resolving = false
    private var resolution = 0L
    private var timeout: Runnable? = null
    private val updates = linkedMapOf<String, NsdManager.ServiceInfoCallback>()

    /** Record updates waiting for the burst to settle, and the flush for it. */
    private val staged = linkedMapOf<String, NsdServiceInfo>()
    private var flusher: Runnable? = null

    fun start() {
        if (Looper.myLooper() != worker.looper) {
            worker.post { start() }
            return
        }
        wanted = true
        if (listener != null) return
        if (!multicastHeld) {
            multicastLock?.let { lock ->
                runCatching { if (!lock.isHeld) lock.acquire() }.onSuccess { multicastHeld = true }
            }
        }
        val next =
            object : NsdManager.DiscoveryListener {
                override fun onDiscoveryStarted(type: String) = Unit

                override fun onStartDiscoveryFailed(type: String, code: Int) {
                    worker.post {
                        if (listener === this) {
                            stop()
                            failed(UiText(R.string.discovery_failed, listOf(code)))
                        }
                    }
                }

                override fun onStopDiscoveryFailed(type: String, code: Int) {
                    worker.post {
                        if (listener === this) {
                            listener = null
                            isRunning = false
                            clear()
                            releaseMulticastLock()
                        }
                    }
                }

                override fun onDiscoveryStopped(type: String) {
                    worker.post {
                        if (listener === this) {
                            listener = null
                            isRunning = false
                            if (wanted) runCatching { start() }
                        }
                    }
                }

                override fun onServiceFound(info: NsdServiceInfo) {
                    worker.post {
                        if (
                            !wanted ||
                                listener !== this ||
                                !info.serviceType.startsWith("_omamic._udp") ||
                                found.size >= 64
                        )
                            return@post
                        found[info.serviceName] = info
                        if (Build.VERSION.SDK_INT >= 34) {
                            watch(info)
                            return@post
                        }
                        if (queue.none { it.serviceName == info.serviceName }) queue.addLast(info)
                        resolveNext()
                    }
                }

                override fun onServiceLost(info: NsdServiceInfo) {
                    worker.post {
                        if (listener !== this) return@post
                        found.remove(info.serviceName)
                        staged.remove(info.serviceName)
                        if (Build.VERSION.SDK_INT >= 34)
                            updates.remove(info.serviceName)?.let {
                                runCatching { nsd.unregisterServiceInfoCallback(it) }
                            }
                        queue.removeAll { it.serviceName == info.serviceName }
                        entries.remove(info.serviceName)
                        publish()
                    }
                }
            }
        listener = next
        isRunning = true
        try {
            nsd.discoverServices("_omamic._udp.", NsdManager.PROTOCOL_DNS_SD, next)
        } catch (error: Exception) {
            stop()
            failed(UiText(R.string.discovery_unavailable, listOf(error.reason())))
        }
    }

    private fun publish() =
        changed(
            entries.values
                .groupBy { it.fingerprint }
                .values
                .map { matches ->
                    val first = matches.first()
                    val endpoints = matches.flatMap { it.endpoints }.distinct()
                    first.copy(endpoint = endpoints.first(), endpoints = endpoints)
                }
        )

    private fun clear(notify: Boolean = true) {
        epoch++
        resolution++
        resolving = false
        timeout?.let(worker::removeCallbacks)
        timeout = null
        flusher?.let(worker::removeCallbacks)
        flusher = null
        staged.clear()
        if (Build.VERSION.SDK_INT >= 34) {
            val callbacks = updates.values.toList()
            updates.clear()
            callbacks.forEach { runCatching { nsd.unregisterServiceInfoCallback(it) } }
        }
        found.clear()
        entries.clear()
        queue.clear()
        if (notify) publish()
    }

    /** Parses the burst's last update per service and publishes once. */
    @androidx.annotation.RequiresApi(34)
    private fun flushStaged() {
        flusher = null
        if (staged.isEmpty()) return
        for ((name, info) in staged) {
            parse(info, info.hostAddresses)?.let { entries[name] = it } ?: entries.remove(name)
        }
        staged.clear()
        publish()
    }

    @androidx.annotation.RequiresApi(34)
    private fun watch(info: NsdServiceInfo) {
        if (updates.containsKey(info.serviceName)) return
        val callback =
            object : NsdManager.ServiceInfoCallback {
                override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {
                    if (updates[info.serviceName] !== this) return
                    updates.remove(info.serviceName)
                    failed(UiText(R.string.address_unavailable_code, listOf(errorCode)))
                }

                override fun onServiceUpdated(updated: NsdServiceInfo) {
                    if (updates[info.serviceName] !== this) return
                    // mDNS record updates arrive in bursts of hundreds; the
                    // parse and the publish run once per burst, not per
                    // callback, or they starve the main thread.
                    staged[info.serviceName] = updated
                    if (flusher == null) {
                        val runnable = Runnable { flushStaged() }
                        flusher = runnable
                        worker.postDelayed(runnable, FLUSH_MS)
                    }
                }

                override fun onServiceLost() {
                    if (updates[info.serviceName] === this) {
                        updates.remove(info.serviceName)?.let {
                            runCatching { nsd.unregisterServiceInfoCallback(it) }
                        }
                        found.remove(info.serviceName)
                        staged.remove(info.serviceName)
                        entries.remove(info.serviceName)
                        publish()
                    }
                }

                override fun onServiceInfoCallbackUnregistered() = Unit
            }
        updates[info.serviceName] = callback
        try {
            nsd.registerServiceInfoCallback(info, Executor { worker.post(it) }, callback)
        } catch (error: Exception) {
            updates.remove(info.serviceName)
            failed(UiText(R.string.address_unavailable, listOf(error.reason())))
        }
    }

    @Suppress("DEPRECATION")
    private fun resolveNext() {
        if (!wanted || resolving || queue.isEmpty()) return
        val info = queue.removeFirst()
        val generation = epoch
        val token = ++resolution
        resolving = true
        fun finish(service: NsdServiceInfo?) {
            if (generation != epoch || token != resolution) return
            resolution++
            timeout?.let(worker::removeCallbacks)
            timeout = null
            resolving = false
            if (wanted && found[info.serviceName] === info && service != null) {
                parse(service, listOfNotNull(service.host))?.let { entries[info.serviceName] = it }
                publish()
            }
            resolveNext()
        }
        timeout =
            Runnable {
                    if (generation == epoch && token == resolution) {
                        finish(null)
                        failed(UiText(R.string.address_timed_out))
                    }
                }
                .also { worker.postDelayed(it, 5000) }
        val callback =
            object : NsdManager.ResolveListener {
                override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {
                    worker.post {
                        if (generation == epoch && token == resolution) {
                            finish(null)
                            failed(UiText(R.string.address_failed, listOf(errorCode)))
                        }
                    }
                }

                override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
                    worker.post { finish(serviceInfo) }
                }
            }
        try {
            nsd.resolveService(info, callback)
        } catch (error: Exception) {
            finish(null)
            failed(UiText(R.string.address_unavailable, listOf(error.reason())))
        }
    }

    @Suppress("DEPRECATION")
    private fun parse(info: NsdServiceInfo, addresses: List<InetAddress>): NearbyComputer? {
        val version = info.attributes["v"]?.toString(Charsets.UTF_8)
        val fingerprint = info.attributes["id"]?.toString(Charsets.UTF_8)?.lowercase()
        if (
            version?.matches(VERSION) != true ||
                fingerprint?.matches(FINGERPRINT) != true ||
                info.port !in 1024..65535
        )
            return null
        val endpoints =
            addresses
                .filterNot { it.isAnyLocalAddress || it.isMulticastAddress }
                .sortedBy { it is Inet6Address }
                .mapNotNull { host ->
                    if (host is Inet6Address) {
                        val base = host.hostAddress?.substringBefore('%') ?: return@mapNotNull null
                        val scope = host.scopeId.takeIf { it != 0 }?.let { "%$it" } ?: ""
                        "[$base$scope]:${info.port}"
                    } else "${host.hostAddress}:${info.port}"
                }
                .distinct()
                .take(16)
        return endpoints.firstOrNull()?.let {
            NearbyComputer(info.serviceName.take(64), fingerprint, it, endpoints, version)
        }
    }

    fun refresh() {
        if (Looper.myLooper() != worker.looper) {
            worker.post { refresh() }
            return
        }
        stop()
        start()
    }

    private fun releaseMulticastLock() {
        if (multicastHeld) {
            multicastLock?.let { lock -> runCatching { if (lock.isHeld) lock.release() } }
            multicastHeld = false
        }
    }

    fun stop() {
        if (Looper.myLooper() != worker.looper) {
            worker.post { stop() }
            return
        }
        val idle =
            listener == null &&
                !wanted &&
                !multicastHeld &&
                entries.isEmpty() &&
                found.isEmpty() &&
                staged.isEmpty() &&
                updates.isEmpty() &&
                queue.isEmpty() &&
                !resolving &&
                timeout == null &&
                flusher == null
        wanted = false
        releaseMulticastLock()
        if (idle) return
        val hadEntries = entries.isNotEmpty()
        clear(notify = false)
        val previous = listener
        listener = null
        isRunning = false
        if (hadEntries) publish()
        previous?.let { runCatching { nsd.stopServiceDiscovery(it) } }
    }
}
