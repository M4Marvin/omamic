package audio.omamic

import android.app.Application
import java.util.Collections
import java.util.WeakHashMap

/**
 * The application owns the process-scoped [SessionController]: one engine,
 * one state flow and one service link for the whole process, independent of
 * how many Activities come and go.
 */
internal class OmamicApplication : Application() {
    val controller: SessionController by lazy { SessionController(this) }
}

/**
 * The controller for this process. A real install uses [OmamicApplication];
 * JVM and Robolectric tests construct plain Applications and get one isolated
 * controller per test Application instead.
 */
internal fun Application.sessionController(): SessionController =
    (this as? OmamicApplication)?.controller ?: TestControllerCache.getOrCreate(this)

internal object TestControllerCache {
    private val controllers = Collections.synchronizedMap(WeakHashMap<Application, SessionController>())

    fun getOrCreate(app: Application): SessionController =
        synchronized(controllers) { controllers[app] } ?: synchronized(controllers) {
            controllers[app] ?: SessionController(app).also { controllers[app] = it }
        }
}