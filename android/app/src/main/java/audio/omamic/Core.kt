package audio.omamic

import android.app.Application
import android.util.Log
import audio.omamic.native.*
import audio.omamic.native.UiCore
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * The app's one core, shared by the screens and the service: everything the screens know lives in
 * Rust; Kotlin renders views and runs effects. The shell PULLS: one long-lived thread blocks on
 * [UiCore.nextBatch] and nothing ever calls into Rust from Rust's threads.
 */
object Core {
    @Volatile private var ui: UiCore? = null

    /** Remembered so effects that arrive during startup can ensure too. */
    @Volatile private var application: Application? = null
    private val closed = AtomicBoolean(false)
    private val pull = Executors.newSingleThreadExecutor { Thread(it, "omamic-pull") }

    private val mutable = MutableStateFlow<UiView?>(null)

    /** The latest view, for screens that collect it. */
    val view = mutable.asStateFlow()

    /** The platform effects, installed before the core starts. */
    @Volatile
    internal lateinit var sink: EffectSink
        private set

    /** Creates the core once; both the screens and the service call this. */
    fun ensure(application: Application): UiCore {
        this.application = application
        ui?.let {
            return it
        }
        val opened: UiCore
        synchronized(this) {
            ui?.let {
                return it
            }
            sink = PlatformEffects(application) as EffectSink
            opened = UiCore()
            ui = opened
        }
        // One pull thread for the core's lifetime: a JVM thread from birth,
        // it blocks on nextBatch, publishes the view and runs the effects
        // in order. Views coalesce in the core; effects queue losslessly.
        pull.execute {
            var seen = 0uL
            while (!closed.get()) {
                val batch = opened.nextBatch(seen)
                Log.d(
                    "omamic",
                    "update v${batch.view.version} effects=[${batch.effects.joinToString { it.javaClass.simpleName }}]",
                )
                mutable.value = batch.view
                if (batch.view.version > seen) {
                    seen = batch.view.version
                }
                batch.effects.forEach { effect ->
                    runCatching { sink.run(effect) }
                        .onFailure { error -> Log.e("omamic", "effect failed", error) }
                }
            }
        }
        // The startup effects ride the same pulled queue: the identity and
        // the preferences load, discovery starts, and the tether gets a
        // look.
        opened.process(Event.Start)
        return opened
    }

    fun process(event: Event) {
        // Effects that arrive while the app is still starting come with the
        // application already remembered by ensure().
        val app = application ?: run {
            Log.e("omamic", "event dropped: the core is not ensured")
            return
        }
        Log.d("omamic", "event ${event.javaClass.simpleName}")
        // Fire and forget: the answers come back through nextBatch, so one
        // queue orders every effect the app runs, and no call site can drop
        // them. Engine effects never cross the bridge.
        ensure(app).process(event)
    }

    /** Stops the core and wakes the pull thread, at teardown. */
    fun shutdown() {
        closed.set(true)
        ui?.shutdown()
    }
}
