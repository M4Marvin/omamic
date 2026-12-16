package audio.omamic

import android.app.Application
import java.lang.ref.WeakReference
import java.util.Collections
import java.util.WeakHashMap

internal class OmamicApplication : Application() {
    val controller: SessionController by lazy { SessionController(this) }

    internal var testController: SessionController? = null
}

internal fun Application.sessionController(): SessionController {
    val omamic = this as? OmamicApplication
    return omamic?.testController ?: omamic?.controller ?: TestControllerCache.getOrCreate(this)
}

internal object TestControllerCache {
    private val controllers =
        Collections.synchronizedMap(WeakHashMap<Application, WeakReference<SessionController>>())

    fun getOrCreate(app: Application): SessionController =
        synchronized(controllers) {
            controllers[app]?.get()
                ?: SessionController(app).also { controllers[app] = WeakReference(it) }
        }

    internal fun clear(app: Application) {
        val existing = synchronized(controllers) { controllers.remove(app)?.get() }
        existing?.closeForTest()
    }

    internal fun clearAll() {
        val existing =
            synchronized(controllers) {
                val all = controllers.values.mapNotNull { it.get() }
                controllers.clear()
                all
            }
        existing.forEach { it.closeForTest() }
    }
}
