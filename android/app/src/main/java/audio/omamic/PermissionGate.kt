package audio.omamic

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import java.util.ArrayDeque

object PermissionGate {

    @Volatile var launcher: ((permissions: List<String>) -> Unit)? = null

    @Volatile var onPermissionOutcome: ((granted: Boolean, localNetwork: Boolean) -> Unit)? = null
    @Volatile var onStartDiscovery: (() -> Unit)? = null

    private data class PendingRequest(
        val permissions: List<String>,
        val onResult: (Map<String, Boolean>) -> Unit,
    )

    private val lock = Any()
    private var activeRequest: PendingRequest? = null
    private val queue = ArrayDeque<PendingRequest>()

    internal fun needsLocalNetwork(context: Context): Boolean =
        Build.VERSION.SDK_INT >= 37 &&
            context.checkSelfPermission(LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

    private fun applicable(permission: String): Boolean =
        when (permission) {
            Manifest.permission.POST_NOTIFICATIONS -> Build.VERSION.SDK_INT >= 33
            LOCAL_NETWORK -> Build.VERSION.SDK_INT >= 37
            else -> true
        }

    fun installLauncher(fn: (List<String>) -> Unit): () -> Unit {
        var launch: List<String>? = null
        synchronized(lock) {
            launcher = fn
            if (activeRequest == null) {
                val next = queue.pollFirst()
                if (next != null) {
                    activeRequest = next
                    launch = next.permissions
                }
            }
        }
        launch?.let(fn)
        return { synchronized(lock) { if (launcher === fn) launcher = null } }
    }

    fun request(
        context: Context,
        permissions: List<String>,
        onResult: (Map<String, Boolean>) -> Unit,
    ) {
        val alreadyGranted = LinkedHashMap<String, Boolean>()
        val missing = ArrayList<String>()
        for (permission in permissions.distinct()) {
            if (!applicable(permission)) {
                alreadyGranted[permission] = true
            } else if (
                context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
            ) {
                alreadyGranted[permission] = true
            } else {
                missing.add(permission)
            }
        }
        if (missing.isEmpty()) {
            onResult(alreadyGranted)
            return
        }
        val pending = PendingRequest(missing) { result -> onResult(alreadyGranted + result) }
        var launch: Pair<List<String>, (List<String>) -> Unit>? = null
        var fail: PendingRequest? = null
        synchronized(lock) {
            if (activeRequest == null) {
                val current = launcher
                if (current == null) {
                    fail = pending
                } else {
                    activeRequest = pending
                    launch = pending.permissions to current
                }
            } else {
                queue.addLast(pending)
            }
        }
        fail?.let { it.onResult(it.permissions.associateWith { false }) }
        launch?.let { (needed, current) -> current(needed) }
    }

    fun requestLocalNetwork(context: Context) {
        if (!needsLocalNetwork(context)) {
            onStartDiscovery?.invoke()
            return
        }
        request(context, listOf(LOCAL_NETWORK)) { results ->
            val granted = results[LOCAL_NETWORK] == true
            if (granted) {
                onStartDiscovery?.invoke()
            } else {
                onPermissionOutcome?.invoke(false, true)
            }
        }
    }

    fun answered(results: Map<String, Boolean>) {
        var done: PendingRequest? = null
        var launch: Pair<List<String>, (List<String>) -> Unit>? = null
        synchronized(lock) {
            done = activeRequest
            activeRequest = null
            if (done != null) {
                val current = launcher
                if (current != null) {
                    val next = queue.pollFirst()
                    if (next != null) {
                        activeRequest = next
                        launch = next.permissions to current
                    }
                }
            }
        }
        launch?.let { (needed, current) -> current(needed) }
        done?.onResult?.invoke(results)
    }

    internal const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
}
